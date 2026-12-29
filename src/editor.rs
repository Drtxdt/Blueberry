//! Selection and content-addressed installation of build-time private editors.
use crate::host::PsReadLineVersion;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/private_editor.rs"));

pub fn export_startup_editors(root: &Path) -> Result<()> {
    for (version, path, bytes, _) in EDITOR_FILES {
        install_asset(&root.join(version).join(path), bytes)?;
    }
    for version in ["2.0.0", "2.4.5"] {
        install_asset(
            &root.join(version).join("blueberry-profile-bridge.dll"),
            include_bytes!(concat!(env!("OUT_DIR"), "/direct-bridge.dll")),
        )?;
    }
    Ok(())
}

pub fn installed_dll_hash(version: PsReadLineVersion) -> Result<&'static str> {
    let version = match version {
        PsReadLineVersion::V200 => "2.0.0",
        PsReadLineVersion::V245 => "2.4.5",
        PsReadLineVersion::Auto => anyhow::bail!("attached editor must report its loaded version"),
    };
    EDITOR_FILES
        .iter()
        .find(|(v, name, ..)| *v == version && is_editor_dll(name))
        .map(|(_, _, _, hash)| *hash)
        .context("missing editor DLL identity")
}

pub fn build_identity() -> serde_json::Value {
    let mut value: serde_json::Value =
        serde_json::from_str(include_str!("../vendor/psreadline/upstream.json"))
            .expect("pinned editor metadata");
    value["files"] = serde_json::json!(EDITOR_FILES.iter().map(|(version,path,_,hash)|
        serde_json::json!({"version":version,"path":path,"sha256":hash})).collect::<Vec<_>>());
    value["standalone_cache"] = serde_json::json!({
        "version": 1,
        "bridge_sha256": format!("{:x}", Sha256::digest(BRIDGE))
    });
    value
}

pub struct SelectedEditor {
    pub module_root: PathBuf,
    pub manifest: PathBuf,
    pub dll_sha256: String,
}

fn manifest_version(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        String::from_utf16(
            &bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect::<Vec<_>>(),
        )
        .ok()?
    } else {
        String::from_utf8(bytes).ok()?
    };
    text.lines().find_map(|line| {
        let (name, value) = line.trim().split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("ModuleVersion") {
            return None;
        }
        let value = value.trim();
        let quote = value.chars().next()?;
        if quote != '\'' && quote != '"' {
            return None;
        }
        let version = value[1..].split(quote).next()?;
        Some(if version == "2.0" {
            "2.0.0".into()
        } else {
            version.into()
        })
    })
}

fn discover(shell: &Path, modules: &[PathBuf]) -> Option<String> {
    if std::env::var("BLUEBERRY_NO_HISTORY").as_deref() == Ok("1")
        && let Some(path) = std::env::var_os("BLUEBERRY_TEST_PSREADLINE_MODULE")
    {
        return manifest_version(Path::new(&path));
    }
    let resolved = if shell.components().count() == 1 {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|root| root.join(shell))
                .find(|path| path.is_file())
        })
    } else {
        None
    };
    let shell = resolved.as_deref().unwrap_or(shell);
    let legacy = shell
        .file_name()?
        .to_string_lossy()
        .eq_ignore_ascii_case("powershell.exe");
    let mut roots = modules.to_vec();
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        roots.push(PathBuf::from(program_files).join(if legacy {
            "WindowsPowerShell/Modules"
        } else {
            "PowerShell/Modules"
        }));
    }
    roots.push(shell.parent()?.join("Modules"));
    for root in roots {
        let module = root.join("PSReadLine");
        if let Some(version) = manifest_version(&module.join("PSReadLine.psd1")) {
            return Some(version);
        }
        let mut versions: Vec<_> = std::fs::read_dir(module)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|entry| manifest_version(&entry.ok()?.path().join("PSReadLine.psd1")))
            .filter_map(|version| {
                let parts = version
                    .split('.')
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .ok()?;
                Some((parts, version))
            })
            .collect();
        versions.sort();
        if let Some((_, version)) = versions.pop() {
            return Some(version);
        }
    }
    None
}

pub fn install_asset(path: &Path, bytes: &[u8]) -> Result<()> {
    if std::fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    std::fs::create_dir_all(path.parent().context("asset parent")?)?;
    let staging = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&staging, bytes)?;
    if let Err(error) = std::fs::rename(&staging, path) {
        let _ = std::fs::remove_file(&staging);
        if std::fs::read(path).ok().as_deref() != Some(bytes) {
            return Err(error.into());
        }
    }
    Ok(())
}

pub fn select(shell: &Path, selection: PsReadLineVersion) -> Result<Option<SelectedEditor>> {
    install_selected(
        shell,
        selection,
        &crate::pty::module_search_paths(shell),
        false,
    )
}

pub(crate) fn select_with_modules(
    shell: &Path,
    selection: PsReadLineVersion,
    modules: &[PathBuf],
) -> Result<Option<SelectedEditor>> {
    let direct = shell.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case("powershell.exe") || name.eq_ignore_ascii_case("pwsh.exe")
    });
    install_selected(shell, selection, modules, direct)
}

// ConsoleHost normally imports PSReadLine before running user profiles and
// the entry script. Only the standalone private module uses this early window.
// Keep both the managed profile export and the original module assets intact.
const BRIDGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/direct-bridge.dll"));
const REQUIRE_BRIDGE: &str = "RequiredAssemblies = 'direct-bridge.dll'\r\n";
const PREPARE_BRIDGE: &str = "\r\n[Blueberry.Direct.Bridge]::PrepareDirectModule([Microsoft.PowerShell.PSConsoleReadLine])\r\n";

fn direct_script(name: &str, bytes: &[u8]) -> Result<Option<String>> {
    match name {
        "PSReadLine.psd1" => {
            let manifest = std::str::from_utf8(bytes)?;
            let (header, module) = manifest
                .split_once("RootModule =")
                .context("missing private editor root module")?;
            ensure!(
                !manifest.contains("RequiredAssemblies"),
                "private editor already has a required assembly"
            );
            Ok(Some(format!(
                "{header}{REQUIRE_BRIDGE}RootModule ={module}"
            )))
        }
        "PSReadLine.psm1" => Ok(Some(format!(
            "{}{PREPARE_BRIDGE}",
            std::str::from_utf8(bytes)?
        ))),
        _ => Ok(None),
    }
}

fn module_root(temp: &Path, version: &str, direct: bool) -> PathBuf {
    let mut digest = Sha256::new();
    for (_, path, _, hash) in EDITOR_FILES.iter().filter(|(v, ..)| *v == version) {
        digest.update(path.as_bytes());
        digest.update(hash.as_bytes());
    }
    if direct {
        digest.update(REQUIRE_BRIDGE);
        digest.update(PREPARE_BRIDGE);
        digest.update(BRIDGE);
    }
    temp.join("blueberry-runtime")
        .join(format!("{:x}", digest.finalize()))
}

// Installation must not replace an existing file or publish a partial DLL.
// The normal launch still verifies every byte and can rebuild an empty cache.
fn publish_dll(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::{ErrorKind, Write};
    use std::os::windows::fs::MetadataExt;
    let folder = path.parent().context("private editor directory")?;
    for part in folder.ancestors() {
        match std::fs::symlink_metadata(part) {
            Ok(meta) => {
                ensure!(
                    meta.is_dir() && meta.file_attributes() & 0x400 == 0,
                    "unexpected editor cache directory"
                );
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !path.try_exists()? {
        std::fs::create_dir_all(folder)?;
        // tempfile persists via MoveFileExW. Give both paths a verbatim
        // prefix so a long TEMP plus the content hash can exceed MAX_PATH.
        let dir = folder.canonicalize()?;
        let dest = dir.join(path.file_name().context("private editor file")?);
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(bytes)?;
        if let Err(e) = file.persist_noclobber(dest)
            && e.error.kind() != ErrorKind::AlreadyExists
        {
            return Err(e.error).context("publish private editor DLL");
        }
    }
    Ok(())
}

fn verify_dll(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Read;
    use std::os::windows::fs::MetadataExt;

    let meta = std::fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.file_attributes() & 0x400 == 0 && meta.len() == bytes.len() as u64,
        "unexpected cached DLL"
    );
    let mut cached = Vec::with_capacity(bytes.len());
    std::fs::File::open(path)?
        .take(bytes.len() as u64 + 1)
        .read_to_end(&mut cached)?;
    ensure!(cached == bytes, "unexpected cached DLL content");
    Ok(())
}

/// Stage just the two assemblies loaded together on first module import.
/// No Shell, profile, discovery, configuration or command index is involved.
pub fn prepare_standalone() -> Result<()> {
    stage_standalone(&std::env::temp_dir())
}

fn stage_standalone(temp: &Path) -> Result<()> {
    ensure!(
        temp.is_absolute(),
        "expected an absolute temporary directory"
    );
    let mut files = Vec::with_capacity(4);
    for version in ["2.0.0", "2.4.5"] {
        let (_, name, bytes, _) = EDITOR_FILES
            .iter()
            .find(|(v, name, ..)| *v == version && is_editor_dll(name))
            .context("private editor DLL missing from build")?;
        let folder = module_root(temp, version, true)
            .join("PSReadLine")
            .join(version);
        files.push((folder.join(name), *bytes));
        files.push((folder.join("direct-bridge.dll"), BRIDGE));
    }
    // Windows can stall for hundreds of milliseconds on the first open of
    // a newly published DLL. Publish all four before waiting for any of the
    // reads. Every path, including a concurrent winner, is still verified.
    for (path, bytes) in &files {
        publish_dll(path, bytes)?;
    }
    for (path, bytes) in &files {
        verify_dll(path, bytes)?;
    }
    Ok(())
}

fn is_editor_dll(name: &str) -> bool {
    matches!(
        name,
        "Microsoft.PowerShell.PSReadLine.dll" | "Microsoft.PowerShell.PSReadLine2.dll"
    )
}

fn install_selected(
    shell: &Path,
    selection: PsReadLineVersion,
    modules: &[PathBuf],
    direct: bool,
) -> Result<Option<SelectedEditor>> {
    let version = match selection {
        PsReadLineVersion::Auto => discover(shell, modules),
        PsReadLineVersion::V200 => Some("2.0.0".into()),
        PsReadLineVersion::V245 => Some("2.4.5".into()),
    };
    let Some(version) = version.filter(|v| v == "2.0.0" || v == "2.4.5") else {
        return Ok(None);
    };
    let module_root = module_root(&std::env::temp_dir(), &version, direct);
    let module = module_root.join("PSReadLine").join(&version);
    let mut dll_sha256 = String::new();
    if direct {
        install_asset(&module.join("direct-bridge.dll"), BRIDGE)?;
    }
    for (_, path, bytes, hash) in EDITOR_FILES.iter().filter(|(v, ..)| *v == version) {
        if direct && let Some(script) = direct_script(path, bytes)? {
            install_asset(&module.join(path), script.as_bytes())?;
        } else {
            install_asset(&module.join(path), bytes)?;
        }
        if is_editor_dll(path) {
            dll_sha256 = (*hash).into();
        }
    }
    ensure!(
        !dll_sha256.is_empty(),
        "private editor is missing from this build"
    );
    Ok(Some(SelectedEditor {
        module_root,
        manifest: module.join("PSReadLine.psd1"),
        dll_sha256,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_staging_is_repeatable_and_never_replaces_a_conflict() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let long_path = temp.path().join("temporary-".repeat(17));
        let root = long_path.as_path();
        std::thread::scope(|scope| -> Result<()> {
            let other = scope.spawn(|| stage_standalone(root));
            stage_standalone(root)?;
            other.join().unwrap()
        })?;
        for (version, selection) in [
            ("2.0.0", PsReadLineVersion::V200),
            ("2.4.5", PsReadLineVersion::V245),
        ] {
            let module = module_root(root, version, true)
                .join("PSReadLine")
                .join(version);
            assert!(!module_root(root, version, false).exists());
            assert_eq!(std::fs::read_dir(&module)?.count(), 2);
            let bridge = module.join("direct-bridge.dll");
            assert_eq!(std::fs::read(&bridge)?, BRIDGE);
            let editor = std::fs::read_dir(&module)?
                .collect::<std::io::Result<Vec<_>>>()?
                .into_iter()
                .find(|f| is_editor_dll(&f.file_name().to_string_lossy()))
                .unwrap();
            let hash = Sha256::digest(std::fs::read(editor.path())?);
            assert_eq!(format!("{hash:x}"), installed_dll_hash(selection)?);
            let mut conflict = BRIDGE.to_vec();
            conflict[0] ^= 1;
            std::fs::write(&bridge, &conflict)?;
            assert!(stage_standalone(root).is_err());
            assert_eq!(std::fs::read(&bridge)?, conflict);
            std::fs::remove_file(&bridge)?;
            stage_standalone(root)?;
            assert_eq!(std::fs::read(&bridge)?, BRIDGE);
        }
        Ok(())
    }

    #[test]
    fn only_the_standalone_editors_prepare_the_packaged_bridge() -> Result<()> {
        for selection in [PsReadLineVersion::V200, PsReadLineVersion::V245] {
            let shell = Path::new("powershell.exe");
            let direct = select_with_modules(shell, selection, &[])?.unwrap();
            let stock = install_selected(shell, selection, &[], false)?.unwrap();
            let core = select_with_modules(Path::new("pwsh.exe"), selection, &[])?.unwrap();
            assert_eq!(core.manifest, direct.manifest);
            assert_eq!(core.dll_sha256, stock.dll_sha256);
            assert_ne!(direct.manifest, stock.manifest);
            assert_eq!(direct.dll_sha256, stock.dll_sha256);
            assert_eq!(
                manifest_version(&direct.manifest),
                manifest_version(&stock.manifest)
            );
            let module = direct.manifest.parent().unwrap();
            assert_eq!(std::fs::read(module.join("direct-bridge.dll"))?, BRIDGE);
            assert_eq!(
                std::fs::read_to_string(&direct.manifest)?.replace(REQUIRE_BRIDGE, ""),
                std::fs::read_to_string(&stock.manifest)?
            );
            let script = std::fs::read_to_string(module.join("PSReadLine.psm1"))?;
            assert_eq!(
                script.strip_suffix(PREPARE_BRIDGE).unwrap(),
                std::fs::read_to_string(stock.manifest.with_file_name("PSReadLine.psm1"))?
            );
        }
        Ok(())
    }

    #[test]
    fn manifest_version_is_literal_and_handles_old_version() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("PSReadLine.psd1");
        for (text, expected) in [
            ("ModuleVersion = '2.0'", Some("2.0.0")),
            ("ModuleVersion='2.4.5'", Some("2.4.5")),
            ("ModuleVersion = (Get-Version)", None),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(manifest_version(&file).as_deref(), expected);
        }
    }
}
