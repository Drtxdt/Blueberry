//! Explicit matrix for Windows machines with both PowerShell editions.
#![cfg(all(windows, debug_assertions))]
use anyhow::{Context, Result};
use blueberry::probe::Harness;
use std::{collections::BTreeMap, path::Path, time::Duration};

#[test]
fn private_editors_complete_without_execution() -> Result<()> {
    for (shell, version) in [
        ("pwsh", "2.4.5"),
        ("powershell", "2.0.0"),
        ("powershell", "2.4.5"),
    ] {
        smoke(shell, version).with_context(|| format!("{shell} / {version}"))?;
    }
    Ok(())
}
fn smoke(shell: &str, version: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "[completion]\nboundary = 'wait'\n")?;
    let args = vec![
        "run".into(),
        "--shell".into(),
        shell.into(),
        "--no-profile".into(),
        "--psreadline-version".into(),
        version.into(),
        "--config".into(),
        config.to_string_lossy().into_owned(),
        "--data-dir".into(),
        dir.path().to_string_lossy().into_owned(),
    ];
    let mut h = Harness::start(
        Path::new(env!("CARGO_BIN_EXE_blueberry")),
        &args,
        dir.path(),
        &BTreeMap::from([
            ("BLUEBERRY_NO_HISTORY".into(), "1".into()),
            ("TERM".into(), "xterm-256color".into()),
        ]),
        String::new(),
    )?;
    let timeout = Duration::from_secs(20);
    h.wait_text("PS ", timeout)?;
    h.send(b"git log --one")?;
    h.wait_text("--oneline", timeout)?;
    h.send(b"\x1b[A\t")?;
    h.wait_text("git log --oneline", timeout)?;
    h.send(b"\x03")?;
    h.wait_text("^C", timeout)?;
    h.send(b"Write-Output 'EDITOR_OK'\r")?;
    h.wait_line("EDITOR_OK", timeout)?;
    h.finish(timeout)
}
