//! Session-private editor. No changes to a user's modules or profiles.
use super::*;
use std::fs;

include!(concat!(env!("OUT_DIR"), "/private_editor.rs"));

#[test]
fn bridge_expects_the_locked_private_editor() {
    let lock: serde_json::Value =
        serde_json::from_str(include_str!("../../vendor/psreadline/upstream.json")).unwrap();
    let patch = lock["patch"].as_str().unwrap();
    assert!(ADAPTER.contains(&format!("$PSScriptRoot, '{patch}', '@SESSION_KEYS@'")));
    assert!(!ADAPTER.contains("@EDITOR_PATCH@"));
}

pub(crate) fn prepare(command: &mut Command, dir: &Path, exe: &Path) -> Result<()> {
    let modules = dir.join("modules");
    for &(version, relative, bytes, _) in EDITOR_FILES {
        let file = modules.join("PSReadLine").join(version).join(relative);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, bytes)?;
    }
    let bridge = dir.join("UnixBridge.dll");
    fs::write(&bridge, BRIDGE)?;
    // Give startup a short head start before tiered compilation competes
    // for CPU. Counting immediately can stall the first prompt on one core,
    // while a long delay can leave compilation queued after editing stops.
    // Keep the 128-call threshold and skip dynamic PGO in this host only.
    // Never compose with user hooks or override an explicit runtime policy.
    if bridge.is_absolute()
        && bridge.to_str().is_some_and(|s| !s.contains(':'))
        && [
            "DOTNET_STARTUP_HOOKS",
            "DOTNET_TieredCompilation",
            "DOTNET_TieredPGO",
            "DOTNET_TC_CallCountingDelayMs",
            "DOTNET_TC_CallCountThreshold",
            "COMPlus_TieredCompilation",
            "COMPlus_TieredPGO",
            "COMPlus_TC_CallCountingDelayMs",
            "COMPlus_TC_CallCountThreshold",
        ]
        .iter()
        .all(|name| env::var_os(name).is_none())
    {
        // The embedded bridge clears all four before Main, even for a
        // user profile that immediately launches another .NET application.
        command
            .env("DOTNET_STARTUP_HOOKS", &bridge)
            .env("DOTNET_TieredPGO", "0")
            .env("DOTNET_TC_CallCountingDelayMs", "0xa")
            .env("DOTNET_TC_CallCountThreshold", "0x80");
    }
    // Include explicit system paths. pwsh may otherwise prepend bundled
    // modules ahead of the private path when normalizing PSModulePath.
    let mut paths = vec![modules];
    if let Some(data) = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    {
        paths.push(data.join("powershell/Modules"));
    }
    paths.push("/usr/local/share/powershell/Modules".into());
    if let Some(current) = env::var_os("PSModulePath") {
        for p in env::split_paths(&current) {
            if !p.as_os_str().is_empty() && !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    let binary = if exe.components().count() > 1 {
        exe.canonicalize()?
    } else {
        env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .map(|p| p.join(exe))
            .find(|p| p.is_file())
            .context("Cannot locate pwsh")?
            .canonicalize()?
    };
    let builtin = binary
        .parent()
        .context("Missing pwsh root")?
        .join("Modules");
    if !paths.contains(&builtin) {
        paths.push(builtin);
    }
    command.env("PSModulePath", env::join_paths(paths)?);
    Ok(())
}
