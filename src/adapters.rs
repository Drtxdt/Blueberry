//! Native shell completion adapters. All activation is scoped to the new
//! shell, with no writes to the user's startup files.
use anyhow::{Context, Result, bail};
use blueberry_cli::Shell;
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub fn default_shell() -> PathBuf {
    #[cfg(unix)]
    if env::var_os("BLUEBERRY_TEST_SHELL").is_none() {
        return env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|s| shell_kind(s).is_some())
            .unwrap_or_else(|| PathBuf::from("/bin/bash"));
    }
    crate::pty::default_shell()
}
/// Resolve common short names before private editor and module discovery.
pub fn executable(path: PathBuf) -> PathBuf {
    if cfg!(windows)
        && path.components().count() == 1
        && path.extension().is_none()
        && shell_kind(&path).is_some_and(Shell::powershell)
    {
        let name = path.with_extension("exe");
        if let Some(paths) = env::var_os("PATH")
            && let Some(exe) = env::split_paths(&paths)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(&name))
                .find(|exe| exe.is_file())
        {
            return exe;
        }
        return name;
    }
    path
}
fn shell_kind(exe: &Path) -> Option<Shell> {
    Some(
        match exe.file_stem()?.to_str()?.to_ascii_lowercase().as_str() {
            "powershell" => Shell::Powershell,
            "pwsh" => Shell::Pwsh,
            "bash" => Shell::Bash,
            "zsh" => Shell::Zsh,
            "fish" => Shell::Fish,
            "nu" | "nushell" => Shell::Nu,
            "xonsh" => Shell::Xonsh,
            "cmd" => Shell::Cmd,
            _ => return None,
        },
    )
}
pub fn standalone(exe: &Path) -> Option<Shell> {
    shell_kind(exe).filter(|shell| !cfg!(windows) || !shell.powershell())
}
pub fn init(shell: Shell) -> String {
    let source = match shell {
        Shell::Bash => include_str!("../shell/adapters/blueberry.bash"),
        Shell::Zsh => include_str!("../shell/adapters/blueberry.zsh"),
        Shell::Fish => include_str!("../shell/adapters/blueberry.fish"),
        Shell::Pwsh | Shell::Powershell => include_str!("../shell/adapters/blueberry.ps1"),
        Shell::Nu => include_str!("../shell/adapters/blueberry.nu"),
        Shell::Xonsh => include_str!("../shell/adapters/blueberry.xsh"),
        Shell::Cmd => include_str!("../shell/adapters/blueberry.cmd"),
    };
    if !source.contains("@ROOTS@") {
        return source.into();
    }
    // Never interpolate arbitrary user specs into executable shell source.
    let roots = blueberry_catalog::roots()
        .chain(
            crate::spec_catalog::Catalog::builtin()
                .nodes
                .keys()
                .map(String::as_str),
        )
        .filter(|name| {
            name.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    source.replace("@ROOTS@", &roots.join(" "))
}
#[derive(Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Integration {
    #[default]
    Native,
    Enhanced,
}

pub fn default_integration(shell: Shell) -> Integration {
    if cfg!(unix) && matches!(shell, Shell::Bash | Shell::Fish | Shell::Zsh)
        || cfg!(blueberry_linux_editor) && shell == Shell::Pwsh
    {
        Integration::Enhanced
    } else {
        if cfg!(target_os = "linux") && shell == Shell::Pwsh {
            eprintln!(
                "Blueberry: this build lacks the Linux pwsh editor. Using native Tab. Install the full Linux Next package for automatic menus."
            );
        }
        Integration::Native
    }
}

// pwsh and its native programs share the foreground process group with
// the wrapper. A caught signal resets to SIG_DFL on exec. SIG_IGN would
// survive exec and leave a native process such as sleep uninterruptible.
#[cfg(unix)]
struct InteractiveInterrupt(nix::sys::signal::SigAction);

#[cfg(unix)]
impl InteractiveInterrupt {
    fn install() -> Result<Self> {
        use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};
        extern "C" fn keep_session(_: i32) {}
        let handler = SigAction::new(
            SigHandler::Handler(keep_session),
            SaFlags::SA_RESTART,
            SigSet::empty(),
        );
        // SAFETY: the handler has static lifetime and performs no operations.
        Ok(Self(unsafe { sigaction(Signal::SIGINT, &handler)? }))
    }
}

#[cfg(unix)]
impl Drop for InteractiveInterrupt {
    fn drop(&mut self) {
        // SAFETY: restore the disposition returned by the matching sigaction.
        let _ = unsafe { nix::sys::signal::sigaction(nix::sys::signal::Signal::SIGINT, &self.0) };
    }
}

pub fn run(
    exe: &Path,
    shell: Shell,
    no_profile: bool,
    config: Option<&Path>,
    integration: Integration,
) -> Result<u32> {
    let temp = tempfile::Builder::new()
        .prefix("blueberry-shell-")
        .tempdir()?;
    #[cfg(unix)]
    let temp = match integration {
        Integration::Enhanced => crate::unix::fit_editor_socket(temp)?,
        Integration::Native => temp,
    };
    let mut command = Command::new(exe);
    command.env("BLUEBERRY_BIN", env::current_exe()?);
    if let Some(config) = config {
        command.env("BLUEBERRY_ADAPTER_CONFIG", config.canonicalize()?);
    }
    let source = match integration {
        Integration::Native => init(shell),
        #[cfg(unix)]
        Integration::Enhanced => crate::unix::start(&mut command, temp.path(), shell, config)?,
        #[cfg(not(unix))]
        Integration::Enhanced => {
            bail!("Bash、Zsh 和 Fish 的增强会话需要 Linux / WSL 原生可执行文件")
        }
    };
    match shell {
        Shell::Bash => {
            let file = temp.path().join("bashrc");
            let profile = if no_profile {
                ""
            } else {
                "if [[ -r ~/.bashrc ]]; then source ~/.bashrc; fi\n"
            };
            fs::write(&file, format!("{profile}{source}"))?;
            command
                .arg("--noprofile")
                .arg("--rcfile")
                .arg(file)
                .arg("-i");
        }
        Shell::Zsh => {
            let old = env::var_os("ZDOTDIR")
                .or_else(|| env::var_os("HOME"))
                .context("missing HOME")?;
            command
                .env("BLUEBERRY_ZDOTDIR", old)
                .env("ZDOTDIR", temp.path());
            let restore = if env::var_os("ZDOTDIR").is_some() {
                "export ZDOTDIR=\"$BLUEBERRY_ZDOTDIR\"\n"
            } else {
                "unset ZDOTDIR\n"
            };
            let profile = if no_profile {
                ""
            } else {
                "[[ ! -r \"$BLUEBERRY_ZDOTDIR/.zshrc\" ]] || source \"$BLUEBERRY_ZDOTDIR/.zshrc\"\n"
            };
            fs::write(
                temp.path().join(".zshrc"),
                format!("{restore}{profile}unset BLUEBERRY_ZDOTDIR\n{source}"),
            )?;
            // -d disables global startup files (e.g. distro compinit prompts).
            // Keep the per-session .zshrc that installs this adapter.
            if no_profile {
                command.arg("-d");
            }
            command.arg("-i");
        }
        Shell::Fish => {
            if no_profile {
                command.arg("--no-config");
            }
            command.arg("-i").arg("-C").arg(source);
        }
        Shell::Powershell | Shell::Pwsh => {
            let file = temp.path().join("init.ps1");
            fs::write(&file, source)?;
            #[cfg(blueberry_linux_editor)]
            if integration == Integration::Enhanced {
                crate::unix::pwsh::prepare(&mut command, temp.path(), exe)?;
            }
            if no_profile {
                command.arg("-NoProfile");
            }
            command.args(["-NoExit", "-File"]).arg(file);
        }
        Shell::Nu => {
            if no_profile {
                command.arg("--no-config-file");
            }
            command.arg("--execute").arg(source);
        }
        Shell::Xonsh => {
            let file = temp.path().join("init.xsh");
            fs::write(&file, source)?;
            command.arg("-i").arg("--rc");
            if !no_profile && let Some(home) = env::var_os("HOME") {
                let profile = Path::new(&home).join(".xonshrc");
                if profile.is_file() {
                    command.arg(profile);
                }
            }
            command.arg(file);
        }
        Shell::Cmd if cfg!(windows) => {
            let file = temp.path().join("init.cmd");
            fs::write(&file, source)?;
            if no_profile {
                command.arg("/D");
            }
            command.arg("/K").arg(file);
        }
        Shell::Cmd => bail!("cmd 仅在 Windows 上可用"),
    }
    // A wrapped interactive shell handles Ctrl+C. Keep the owning process
    // and its session-private socket alive across interrupts.
    #[cfg(unix)]
    let _interrupt = InteractiveInterrupt::install()?;
    let mut child = command
        .spawn()
        .with_context(|| format!("无法启动 {}", exe.display()))?;
    let status = child.wait()?;
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return Ok(128 + signal as u32);
    }
    Ok(status.code().unwrap_or(1) as u32)
}

pub fn capabilities(shell: Shell) -> serde_json::Value {
    let (editor, enhanced, automatic, units) = match shell {
        Shell::Bash => ("readline", cfg!(unix), cfg!(blueberry_readline), "editor"),
        Shell::Fish => ("commandline", cfg!(unix), cfg!(unix), "characters"),
        Shell::Zsh => ("zle", cfg!(unix), cfg!(unix), "characters"),
        Shell::Pwsh | Shell::Powershell => {
            let enabled = cfg!(windows) || cfg!(blueberry_linux_editor) && shell == Shell::Pwsh;
            ("PSReadLine", enabled, enabled, "utf16")
        }
        _ => ("native", false, false, "native"),
    };
    serde_json::json!({"name":format!("{shell:?}").to_lowercase(),"editor":editor,
        "enhanced_available":enhanced,"automatic_supported":automatic,"cursor":units,
        "native_tab":!shell.powershell(),"byte_offsets":"utf8"})
}
