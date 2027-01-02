#![cfg(all(windows, debug_assertions))]

//! End-to-end Beta checks against a real Blueberry host and a real
//! PSReadLine runspace. The tests deliberately use only temporary
//! directories and disable PSReadLine history.

use anyhow::{Context, Result, bail, ensure};
use blueberry::{config, probe::Harness};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tempfile::{TempDir, tempdir};
#[path = "support/workflow_cases.rs"]
mod workflow_cases;

const PTY_TIMEOUT: Duration = Duration::from_secs(20);

struct RunningHost {
    harness: Harness,
    data_dir: TempDir,
    _cwd: TempDir,
    edit_path: PathBuf,
    native_marker: PathBuf,
}

impl Drop for RunningHost {
    fn drop(&mut self) {
        let _ = self.harness.save_evidence(self.data_dir.path());
    }
}

fn protocol_chord(suffix: char) -> Vec<u8> {
    // F12 remains the protocol default in the temporary config. Keeping the
    // encoder here in sync with src/input.rs makes each test exercise the
    // actual PSReadLine reserved handler, rather than a shell-side shortcut.
    format!("\x1b[24~{suffix}").into_bytes()
}

fn ctrl_alt_space_records() -> &'static [u8] {
    // CSI-u retains both modifiers through Windows Server 2022 ConPTY.
    b"\x1b[32;7u"
}

fn ctrl_space_records() -> &'static [u8] {
    // Use CSI-u instead of ambiguous NUL or version-specific Win32 records.
    b"\x1b[32;5u"
}

#[test]
fn terminal_guided_package_form_fills_without_execution_and_cancel_preserves_line() -> Result<()> {
    let mut host = start_host()?;
    let mode_path = host._cwd.path().join("argument-mode.txt");
    send_command(
        &mut host.harness,
        &format!(
            "[IO.File]::WriteAllText('{}', [string]($PSVersionTable.PSVersion -lt [version]'7.3' -or $PSNativeCommandArgumentPassing -eq 'Legacy')); Write-Output BB_ARGUMENT_MODE_READY",
            mode_path.to_string_lossy().replace('\'', "''")
        ),
        "BB_ARGUMENT_MODE_READY",
    )?;
    let legacy = fs::read_to_string(mode_path)? == "True";
    clear_line(&mut host.harness)?;
    host.harness.send_text("cargo test -p --release")?;
    host.harness.send(&b"\x1b[D".repeat(" --release".len()))?;
    read_real_buffer(
        &mut host.harness,
        "guided form original cursor",
        "cargo test -p --release",
        Some("cargo test -p".len() as u64),
    )?;
    host.harness.send(b"\x1b[112;7u")?;
    wait_for_presented_hub_candidate(&mut host.harness, "编辑当前命令 · 继续填写 Cargo 包")?;
    // Drain late ordinary completion/history replies before accepting. They
    // must not replace the selected hub operation with a normal -p menu.
    let until = Instant::now() + Duration::from_millis(400);
    while Instant::now() < until {
        if let Err(error) = host.harness.pump(Duration::from_millis(50))
            && error.downcast_ref::<std::sync::mpsc::RecvTimeoutError>()
                != Some(&std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            return Err(error);
        }
        ensure!(
            selected_candidate_line(&host.harness.viewport_contents())
                .is_some_and(|line| candidate_line_has(line, "编辑当前命令 · 继续填写 Cargo 包")),
            "late ordinary completion replaced the displayed hub operation"
        );
    }
    host.harness.send_text("\r")?;
    wait_until(
        &mut host.harness,
        "package parameter form",
        PTY_TIMEOUT,
        |screen| screen.contains("工作区包"),
    )?;
    host.harness.send_text("blue berry")?;
    wait_until(
        &mut host.harness,
        "typed package value",
        PTY_TIMEOUT,
        |screen| screen.contains("当前值：blue berry"),
    )?;
    host.harness.send_text("\r")?;
    let result = host.harness.event("edit_result", PTY_TIMEOUT)?;
    ensure!(result["applied"] == true, "guided edit rejected: {result}");
    read_real_buffer(
        &mut host.harness,
        "guided package",
        if legacy {
            "cargo test -p '\"blue berry\"' --release"
        } else {
            "cargo test -p 'blue berry' --release"
        },
        None,
    )?;

    Ok(())
}

#[test]
fn terminal_guided_form_cancel_preserves_original_line() -> Result<()> {
    let mut host = start_host()?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("cargo test -p --release")?;
    host.harness.send(&b"\x1b[D".repeat(" --release".len()))?;
    read_real_buffer(
        &mut host.harness,
        "cancelable form original cursor",
        "cargo test -p --release",
        Some("cargo test -p".len() as u64),
    )?;
    host.harness.send(b"\x1b[112;7u")?;
    wait_for_presented_hub_candidate(&mut host.harness, "编辑当前命令 · 继续填写 Cargo 包")?;
    host.harness.send_text("\r")?;
    wait_until(
        &mut host.harness,
        "cancelable package form",
        PTY_TIMEOUT,
        |screen| screen.contains("工作区包"),
    )?;
    host.harness.send_text("\x1b")?;
    read_real_buffer(
        &mut host.harness,
        "canceled package",
        "cargo test -p --release",
        Some("cargo test -p".len() as u64),
    )?;
    Ok(())
}

#[test]
fn malformed_cargo_form_keeps_completion_and_native_history_alive() -> Result<()> {
    let mut host = start_host()?;
    fs::write(host._cwd.path().join("Cargo.toml"), "[workspace\nbroken")?;
    clear_line(&mut host.harness)?;
    let original = "cargo test -p --release";
    host.harness.send_text(original)?;
    host.harness.send(&b"\x1b[D".repeat(" --release".len()))?;
    read_real_buffer(
        &mut host.harness,
        "before malformed form",
        original,
        Some(13),
    )?;
    host.harness.send(b"\x1b[112;7u")?;
    wait_for_presented_hub_candidate(&mut host.harness, "编辑当前命令 · 继续填写 Cargo 包")?;
    host.harness.send(b"\r")?;
    host.harness.wait_text("填写参数：工作区包", PTY_TIMEOUT)?;
    host.harness.wait_text("Cargo.toml", PTY_TIMEOUT)?;
    host.harness.send_text("\x1b")?;
    read_real_buffer(
        &mut host.harness,
        "cancel malformed form",
        original,
        Some(13),
    )?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("git ")?;
    host.harness.wait_text("archive", PTY_TIMEOUT)?;
    clear_line(&mut host.harness)?;
    send_command(
        &mut host.harness,
        "Write-Output BB_FORM_RECOVERED",
        "BB_FORM_RECOVERED",
    )?;
    host.harness.send(b"\x1b[A")?;
    // History browsing intentionally defers automatic buffer-query chords.
    // Observe the current cursor row, not an earlier echoed command/output.
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let screen = host.harness.screen_snapshot();
        let row = screen
            .rows(0, screen.size().1)
            .nth(screen.cursor_position().0 as usize)
            .unwrap_or_default();
        if row.contains("Write-Output BB_FORM_RECOVERED") {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "native history did not recall after form error"
        );
        let _ = host.harness.pump(Duration::from_millis(20));
    }
    clear_line(&mut host.harness)?;
    host.harness.finish(PTY_TIMEOUT)
}

#[test]
fn nested_builtin_workflows_fill_without_execution() -> Result<()> {
    let mut host = start_host()?;
    let mode_path = host._cwd.path().join("workflow-mode.txt");
    send_command(
        &mut host.harness,
        &format!(
            "[IO.File]::WriteAllText('{}', [string]($PSVersionTable.PSVersion -lt [version]'7.3' -or $PSNativeCommandArgumentPassing -ne 'Standard')); Write-Output BB_WORKFLOW_READY",
            mode_path.to_string_lossy().replace('\'', "''")
        ),
        "BB_WORKFLOW_READY",
    )?;
    // This fixture's git.cmd selects Legacy under PS7 Windows mode as well.
    let legacy_git = fs::read_to_string(mode_path)? == "True";
    for (name, values, expected) in workflow_cases::CASES {
        clear_line(&mut host.harness)?;
        host.harness.send(b"\x1b[112;7u")?;
        host.harness.wait_text("工作台", PTY_TIMEOUT)?;
        host.harness.send_text(name)?;
        let deadline = Instant::now() + PTY_TIMEOUT;
        loop {
            let event = host.harness.event(
                "hub_presented",
                deadline.saturating_duration_since(Instant::now()),
            )?;
            if event["label"] == *name && event["query"] == *name && event["incomplete"] == false {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "workflow query was not painted: {name}"
            );
        }
        host.harness.send(b"\r")?;
        for (index, value) in values.iter().enumerate() {
            host.harness
                .wait_text(&format!("参数 {}/{}", index + 1, values.len()), PTY_TIMEOUT)?;
            // Consecutive workflows can show the same "2/2" text. Require
            // the completed frame for this field before entering its value,
            // and the actual edited field before moving on.
            let deadline = Instant::now() + PTY_TIMEOUT;
            let mut sent = false;
            loop {
                let frame = host
                    .harness
                    .event(
                        "hub_presented",
                        deadline.saturating_duration_since(Instant::now()),
                    )
                    .with_context(|| {
                        format!(
                            "{name} field {} / {} waiting for {}",
                            index + 1,
                            values.len(),
                            if sent { "input echo" } else { "form" }
                        )
                    })?;
                if frame["field"] == serde_json::json!([index + 1, values.len()]) {
                    if !sent {
                        if value.is_empty() {
                            break;
                        }
                        host.harness.send_text(value)?;
                        sent = true;
                    } else if frame["query"] == *value {
                        break;
                    }
                }
                ensure!(
                    Instant::now() < deadline,
                    "stale workflow field: {name} at {index}"
                );
            }
            host.harness.send(b"\r")?;
        }
        let edit = host.harness.event("edit_result", PTY_TIMEOUT)?;
        ensure!(edit["applied"] == true, "workflow rejected: {name}: {edit}");
        let expected = if legacy_git && expected.starts_with("git worktree add") {
            expected.replace("'../work tree'", "'\"../work tree\"'")
        } else {
            (*expected).to_owned()
        };
        let buffer = read_real_buffer(&mut host.harness, name, &expected, None)?;
        ensure!(
            buffer["line"] == expected,
            "workflow changed native edit: {name}: {buffer}"
        );
    }
    clear_line(&mut host.harness)?;
    send_command(
        &mut host.harness,
        "Write-Output BB_WORKFLOW_EDITABLE",
        "BB_WORKFLOW_EDITABLE",
    )?;
    host.harness.finish(PTY_TIMEOUT)
}

#[test]
fn terminal_purpose_search_inserts_command_tokens_and_restores_normal_completion() -> Result<()> {
    let mut host = start_host()?;
    let config_path = host.data_dir.path().join("config.toml");
    let mut config: config::Config = toml::from_str(&fs::read_to_string(&config_path)?)?;
    config.ui.icon_style = "nerd".into();
    fs::write(config_path, toml::to_string(&config)?)?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("查看分支")?;
    let _ = request_buffer(&mut host.harness, "查看分支")?;
    host.harness.send(b"\x1b[102;7u")?;
    host.harness.wait_text("git branch", PTY_TIMEOUT)?;
    let _ = accept_selected(&mut host.harness)?;
    let buffer = request_buffer(&mut host.harness, "git branch")?;
    ensure!(
        buffer["line"]
            .as_str()
            .is_some_and(|s| s.trim_end() == "git branch"),
        "invalid search insertion: {buffer}"
    );
    clear_line(&mut host.harness)?;
    host.harness.send_text("codex --model ")?;
    let buffer = request_buffer(&mut host.harness, "codex --model")?;
    host.harness.wait_text("<MODEL>", PTY_TIMEOUT)?;
    ensure!(
        buffer["line"]
            .as_str()
            .is_some_and(|s| !s.contains("<MODEL>")),
        "hint entered the buffer: {buffer}"
    );
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}

#[test]
fn terminal_static_function_metadata_refreshes_values_without_execution() -> Result<()> {
    let mut host = start_host()?;
    send_command(
        &mut host.harness,
        "function global:SS-Knowledge { param([ValidateSet('fast','slow')][string]$Mode) dynamicparam { throw 'must not execute' } process { throw 'must not execute' } }; Write-Output SS_METADATA_READY",
        "SS_METADATA_READY",
    )?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("SS-Knowledge -Mode ")?;
    let _ = request_buffer(&mut host.harness, "SS-Knowledge")?;
    let metadata = host.harness.event("command_metadata", PTY_TIMEOUT)?;
    let _: blueberry::knowledge::HelpPage = serde_json::from_value(metadata["page"].clone())?;
    wait_until(
        &mut host.harness,
        "learned enum menu",
        PTY_TIMEOUT,
        |screen| {
            screen
                .lines()
                .any(|line| line.contains("│") && line.contains(" fast "))
        },
    )?;
    select_candidate(&mut host.harness, "fast")?;
    let _ = accept_selected(&mut host.harness)?;
    let buffer = request_buffer(&mut host.harness, "SS-Knowledge -Mode fast")
        .context("accept statically learned enum")?;
    ensure!(
        buffer["line"]
            .as_str()
            .is_some_and(|line| line.trim_end() == "SS-Knowledge -Mode fast"),
        "unexpected learned value: {buffer}"
    );
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}

fn ps_quote(value: &Path) -> String {
    format!("'{}'", value.to_string_lossy().replace('\'', "''"))
}

fn start_host() -> Result<RunningHost> {
    start_host_with_unpainted_reply(false)
}

fn start_host_with_unpainted_reply(inject_reply: bool) -> Result<RunningHost> {
    start_isolated_host(inject_reply, false)
}

fn start_isolated_host(inject_reply: bool, learning: bool) -> Result<RunningHost> {
    let evidence = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/nested-terminal-evidence");
    fs::create_dir_all(&evidence)?;
    let cwd = tempdir().context("create terminal test cwd")?;
    fs::write(
        cwd.path().join("git.cmd"),
        b"@echo off\r\necho GIT_ARGS:%*\r\n",
    )
    .context("create deterministic git.cmd")?;
    fs::write(
        cwd.path().join("中文😀 文件.txt"),
        b"Blueberry Unicode fixture",
    )
    .context("create Unicode path fixture")?;

    let mut data_dir = tempfile::Builder::new()
        .prefix("data-")
        .tempdir_in(&evidence)?;
    data_dir.disable_cleanup(true);
    let config_path = data_dir.path().join("config.toml");
    fs::write(&config_path, config::example()).context("write temporary config")?;

    let inherited_path = std::env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![cwd.path().to_owned()];
    paths.extend(std::env::split_paths(&inherited_path));
    let path = std::env::join_paths(paths).context("construct deterministic PATH")?;
    let token = format!("terminal-beta-{}", uuid::Uuid::new_v4());
    let native_marker = cwd.path().join("native-called.txt");
    let input_trace = data_dir.path().join("input-trace.txt");
    let clipboard_fixture = cwd.path().join("clipboard-fixture.txt");
    let mut env = BTreeMap::from([
        (
            "APPDATA".to_owned(),
            data_dir.path().to_string_lossy().into_owned(),
        ),
        ("PATH".to_owned(), path.to_string_lossy().into_owned()),
        ("PATHEXT".to_owned(), ".COM;.EXE;.BAT;.CMD".to_owned()),
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("NO_COLOR".to_owned(), "1".to_owned()),
        ("BLUEBERRY_NO_HISTORY".to_owned(), "1".to_owned()),
        // Debug hosts mirror protocol frames to this probe token without
        // changing the private child-shell token used by the live adapter.
        ("BLUEBERRY_PROBE_TOKEN".to_owned(), token.clone()),
        ("BLUEBERRY_TEST_INPUT_RECORDS".into(), "1".into()),
        (
            "BLUEBERRY_NATIVE_MARKER".to_owned(),
            native_marker.to_string_lossy().into_owned(),
        ),
        (
            "BLUEBERRY_TEST_CLIPBOARD_FILE".to_owned(),
            clipboard_fixture.to_string_lossy().into_owned(),
        ),
        (
            "BLUEBERRY_TEST_INPUT_TRACE".to_owned(),
            input_trace.to_string_lossy().into_owned(),
        ),
    ]);
    if learning {
        // The parent uses real learning with a throwaway APPDATA root.
        // The child shell is still told not to load or save PSReadLine history.
        env.insert("BLUEBERRY_NO_HISTORY".into(), "0".into());
        let mut settings: config::Config = toml::from_str(config::example())?;
        settings.history.ignore_psreadline = true;
        settings.learning.enabled = true;
        fs::write(&config_path, toml::to_string(&settings)?)?;
    }
    if inject_reply {
        env.insert("BLUEBERRY_TEST_UNPAINTED_COMPLETION".into(), "1".into());
    }
    let transport = std::env::var("BLUEBERRY_TEST_TRANSPORT").unwrap_or_else(|_| "osc".into());
    let args = vec![
        "--config".to_owned(),
        config_path.to_string_lossy().into_owned(),
        "run".to_owned(),
        "--host-mode".to_owned(),
        "nested".to_owned(),
        "--transport".to_owned(),
        transport.clone(),
        "--no-profile".to_owned(),
        "--data-dir".to_owned(),
        data_dir.path().to_string_lossy().into_owned(),
        "--trace".into(),
        data_dir
            .path()
            .join("trace.jsonl")
            .to_string_lossy()
            .into_owned(),
    ];
    let program = std::env::var_os("BLUEBERRY_TEST_PRODUCT_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_blueberry")));
    let mut harness = Harness::start(&program, &args, cwd.path(), &env, token)
        .with_context(|| format!("start {}", program.display()))?;
    harness
        .wait_text("PS ", PTY_TIMEOUT)
        .context("wait for the initial PowerShell prompt")?;
    // Do not let bootstrap messages from the first prompt satisfy a later
    // lifecycle assertion.
    let mut capabilities = None;
    let mut prompted = false;
    let mut commands_complete = false;
    let deadline = Instant::now() + PTY_TIMEOUT;
    while capabilities.is_none() || !prompted || !commands_complete {
        let event = harness
            .event_any(
                &["capabilities", "prompt_end", "commands"],
                deadline.saturating_duration_since(Instant::now()),
            )
            .with_context(|| format!("initial events: capabilities={}, prompt={prompted}, complete commands={commands_complete}; evidence={}", capabilities.is_some(), data_dir.path().display()))?;
        match event["event"].as_str() {
            Some("capabilities") => capabilities = Some(event),
            Some("prompt_end") => prompted = true,
            Some("commands") => commands_complete |= event["complete"] == true,
            _ => unreachable!(),
        }
    }
    let capabilities = capabilities.context("missing initial capabilities")?;
    ensure!(
        capabilities["capabilities"]["command_metadata"] == true,
        "missing metadata capability: {capabilities}"
    );
    ensure!(
        capabilities["transport"] == transport,
        "requested transport was not active: {capabilities}"
    );

    let session_dir = fs::read_dir(data_dir.path())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("session-"))
        })
        .context("locate host session directory")?;
    Ok(RunningHost {
        harness,
        edit_path: session_dir.join("edit.json"),
        data_dir,
        _cwd: cwd,
        native_marker,
    })
}

#[test]
fn terminal_workbench_reloads_external_store_and_keeps_last_good_snapshot() -> Result<()> {
    let mut host = start_host()?;
    let path = host.data_dir.path().join("Blueberry/commands.toml");
    fs::create_dir_all(path.parent().context("commands directory")?)?;
    fs::write(
        &path,
        "schema_version = 2\n[[favorites]]\nname = 'Reload Before'\ncommand = 'git status'\n",
    )?;
    host.harness.send(b"\x1b[112;7u")?;
    wait_for_live_store(&mut host.harness, "first live favorite", |screen| {
        screen.contains("Reload Before")
    })?;
    fs::write(
        &path,
        "schema_version = 2\n[[favorites]]\nname = 'Reload After'\ncommand = 'cargo test'\n",
    )?;
    wait_for_live_store(&mut host.harness, "external favorite update", |screen| {
        screen.contains("Reload After") && !screen.contains("Reload Before")
    })?;
    fs::write(&path, "schema_version = 2\n[[favorites]]\nname = '")?;
    wait_for_live_store(&mut host.harness, "store error", |screen| {
        screen.contains("收藏文件读取失败") && screen.contains("Reload After")
    })?;
    fs::write(
        &path,
        "schema_version = 2\n[[favorites]]\nname = 'Reload Fixed'\ncommand = 'git log'\n",
    )?;
    wait_for_live_store(&mut host.harness, "recovered favorite", |screen| {
        screen.contains("Reload Fixed") && !screen.contains("Reload After")
    })?;
    host.harness.send_text("\x1b")?;
    read_real_buffer(&mut host.harness, "closed workbench", "", Some(0))?;
    Ok(())
}

fn wait_for_live_store(
    harness: &mut Harness,
    description: &str,
    predicate: impl Fn(&str) -> bool,
) -> Result<()> {
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let screen = harness.viewport_contents();
        if predicate(&screen) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("timed out waiting for {description}; screen:\n{screen}");
        }
        // The cache monitor polls at 750 ms. An empty receive window is
        // normal while waiting for its background notification.
        let _ = harness.pump(Duration::from_millis(100));
    }
}

fn wait_until(
    harness: &mut Harness,
    description: &str,
    timeout: Duration,
    mut predicate: impl FnMut(&str) -> bool,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        let contents = harness.viewport_contents();
        if predicate(&contents) {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out waiting for {description}; screen:\n{contents}");
        }
        harness
            .pump(remaining)
            .with_context(|| format!("while waiting for {description}"))?;
    }
}

fn clear_line(harness: &mut Harness) -> Result<()> {
    // Do not concatenate Esc with Ctrl+A: VT input may decode that as an
    // Alt chord. Observe the actual cleared ReadLine buffer before continuing.
    harness.send(b"\x01\x7f")?;
    // Establish an editor-side barrier. Older empty buffer events can remain
    // queued after acceptance, so observing "" alone is not a fresh clear.
    let marker = format!(
        "# clear-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    );
    harness.send_text(&marker)?;
    let observed = request_buffer(harness, &marker)?;
    ensure!(
        observed["line"] == marker,
        "clear barrier did not replace the previous line: {observed}"
    );
    harness.send(b"\x01\x7f")?;
    // Here the line has been cleared, so there is no continuation handler to
    // serialize with. Read it without the public trigger's empty-line menu.
    harness.send(&protocol_chord('s'))?;
    loop {
        if harness.event("buffer", PTY_TIMEOUT)?["line"] == "" {
            return wait_until(harness, "cleared menu", PTY_TIMEOUT, |screen| {
                !screen.lines().any(|line| line.contains("› "))
            });
        }
    }
}

fn send_command(harness: &mut Harness, command: &str, marker: &str) -> Result<()> {
    clear_line(harness)?;
    harness.send_text(command)?;
    let buffer = request_buffer(harness, command)?;
    ensure!(
        buffer["line"].as_str() == Some(command),
        "incomplete editor command: {buffer}"
    );
    harness.send_text("\r")?;
    harness.event("execute", PTY_TIMEOUT)?;
    harness.wait_text(marker, PTY_TIMEOUT)?;
    harness.event("prompt_end", PTY_TIMEOUT)?;
    Ok(())
}

fn cancel_to_prompt(harness: &mut Harness) -> Result<()> {
    harness.send(b"\x03")?;
    harness.event("prompt_end", PTY_TIMEOUT)?;
    Ok(())
}

fn request_buffer(harness: &mut Harness, expected_fragment: &str) -> Result<Value> {
    // Ctrl+Space is the public trigger and lets the host serialize this
    // request with any prompt/continuation input it has just forwarded. A
    // physical F12,s chord races the adapter's own continuation handler and
    // a bare NUL is rendered as `2` by the outer ConPTY input path.
    harness.send(ctrl_space_records())?;
    loop {
        let value = harness.event("buffer", PTY_TIMEOUT)?;
        if value["line"]
            .as_str()
            .is_some_and(|line| line.contains(expected_fragment))
        {
            return Ok(value);
        }
    }
}

fn read_real_buffer(
    harness: &mut Harness,
    description: &str,
    expected_line: &str,
    expected_cursor: Option<u64>,
) -> Result<Value> {
    // Move left and right through PSReadLine to request a fresh serialized
    // buffer without changing the final line or cursor. These are editor keys,
    // so an asynchronously refreshed completion menu cannot consume them as a
    // selection or acceptance action.
    harness.send(b"\x1b[D\x1b[C")?;
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out reading real PSReadLine buffer for {description}");
        }
        let value = harness.event("buffer", remaining)?;
        let line_matches = value["line"]
            .as_str()
            .is_some_and(|line| line.contains(expected_line));
        let cursor_matches = expected_cursor.is_none_or(|cursor| value["cursor"] == cursor);
        if line_matches && cursor_matches {
            return Ok(value);
        }
    }
}

fn wait_absent(harness: &mut Harness, path: &Path, description: &str) -> Result<()> {
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        if !path.exists() {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!(
                "timed out waiting for {description}; screen:\n{}",
                harness.viewport_contents()
            );
        }
        let _ = harness.pump(remaining.min(Duration::from_millis(50)));
    }
}

fn wait_for_presented_hub_candidate(harness: &mut Harness, label: &str) -> Result<()> {
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let presented = harness.event(
            "hub_presented",
            deadline.saturating_duration_since(Instant::now()),
        )?;
        if presented["label"].as_str() == Some(label) && presented["incomplete"] == false {
            ensure!(
                selected_candidate_line(&harness.viewport_contents())
                    .is_some_and(|line| candidate_line_has(line, label)),
                "completed hub frame disagrees with selected candidate: {presented}"
            );
            return Ok(());
        }
    }
}

fn select_candidate(harness: &mut Harness, label: &str) -> Result<()> {
    wait_until(
        harness,
        &format!("real candidate before {label}"),
        PTY_TIMEOUT,
        |screen| {
            selected_candidate_line(screen).is_some()
                && screen.lines().any(|line| candidate_line_has(line, label))
        },
    )?;
    navigate_to_candidate(harness, label)
}

fn select_buffer_candidate(
    harness: &mut Harness,
    line: &str,
    cursor: usize,
    label: &str,
) -> Result<()> {
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let presented = harness.event(
            "completion_presented",
            deadline.saturating_duration_since(Instant::now()),
        )?;
        if presented["bytes"] == line.len() && presented["cursor_byte"] == cursor {
            let selected = presented["label"]
                .as_str()
                .context("missing selected label")?;
            ensure!(
                selected_candidate_line(&harness.viewport_contents())
                    .is_some_and(|row| candidate_line_has(row, selected)),
                "presented edit and visible selection disagree: {presented}"
            );
            break;
        }
    }
    navigate_to_candidate(harness, label)
}

fn navigate_to_candidate(harness: &mut Harness, label: &str) -> Result<()> {
    let deadline = Instant::now() + PTY_TIMEOUT;
    for _ in 0..128 {
        let contents = harness.viewport_contents();
        if selected_candidate_line(&contents).is_some_and(|line| candidate_line_has(line, label)) {
            return Ok(());
        }
        harness.send(b"\x1b[B")?;
        harness.event("navigation_presented", PTY_TIMEOUT)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        wait_until(harness, "menu navigation repaint", remaining, |screen| {
            selected_candidate_line(screen).is_some()
        })?;
    }
    bail!(
        "candidate {label} was never selected (transport={}, selected={:?}); screen:\n{}",
        std::env::var("BLUEBERRY_TEST_TRANSPORT").unwrap_or_else(|_| "osc".into()),
        selected_candidate_line(&harness.viewport_contents()),
        harness.viewport_contents(),
    )
}

fn selected_candidate_line(contents: &str) -> Option<&str> {
    contents.lines().find(|line| {
        line.contains("› ")
            && !line.contains("正在加载候选")
            && !line.contains("环境刷新中")
            && !line.contains("无匹配命令")
            && !line.contains("提示 · 请继续输入")
            && !line.contains("Blueberry ")
            && !line.contains("请输入参数值")
    })
}

fn candidate_line_has(line: &str, label: &str) -> bool {
    // The prompt can itself end in the requested text (e.g. "> git").
    // A detail pane may also mention a label that is not a selectable row.
    line.split('│').nth(1).is_some_and(|cell| {
        cell.contains(&format!(" {label} ")) || cell.trim_end().ends_with(&format!(" {label}"))
    })
}

#[test]
fn loading_notice_is_not_a_selectable_candidate() {
    assert!(!candidate_line_has("PS C:\\repo> git", "git"));
    assert!(!candidate_line_has("│ › other │ git │", "git"));
    assert!(candidate_line_has("│ › git │ git │", "git"));
    assert!(selected_candidate_line("│ › 正在加载候选… │\n│ 提示 · 请继续输入 │").is_none());
    assert_eq!(
        selected_candidate_line("│ › 中文😀 文件.txt  文件 │"),
        Some("│ › 中文😀 文件.txt  文件 │")
    );
}

fn accept_selected(harness: &mut Harness) -> Result<Value> {
    harness.send_text("\t")?;
    let state = harness.event("accept_state", PTY_TIMEOUT)?;
    ensure!(
        state["revision"] == state["presented_revision"]
            && state["line_matches"] == true
            && state["cursor_matches"] == true
            && state["prompt"] == true
            && state["dismissed"] == false,
        "displayed candidate could not be accepted: {state}"
    );
    let result = harness.event("edit_result", PTY_TIMEOUT)?;
    ensure!(
        result["applied"] == true,
        "selected edit was rejected: {result}"
    );
    Ok(result)
}

fn native_probe_command(path: &Path) -> String {
    format!(
        "function Test-BlueberryNative {{ param([string]$Value); Write-Output ('NATIVE:' + $Value) }}; Register-ArgumentCompleter -CommandName Test-BlueberryNative -ParameterName Value -ScriptBlock {{ param($commandName,$parameterName,$wordToComplete,$commandAst,$fakeBoundParameters); [IO.File]::AppendAllText({}, [string]::Concat('called',[char]10)); [System.Management.Automation.CompletionResult]::new('alpha','alpha',[System.Management.Automation.CompletionResultType]::ParameterValue,'native alpha') }}; Write-Output SS_NATIVE_READY",
        ps_quote(path)
    )
}

fn usage_snapshot(host: &mut RunningHost) -> Result<Value> {
    let path = host.data_dir.path().join("Blueberry/usage.json");
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        if let Ok(bytes) = fs::read(&path)
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
            && value["entries"]
                .as_object()
                .is_some_and(|entries| !entries.is_empty())
        {
            return Ok(value);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!(
                "timed out waiting for applied learning statistic; screen:\n{}",
                host.harness.viewport_contents()
            );
        }
        let _ = host.harness.pump(remaining.min(Duration::from_millis(50)));
    }
}

#[test]
fn terminal_beta_cancel_during_buffer_callback_is_delivered_to_editor() -> Result<()> {
    let mut host = start_host()?;
    let mode_file = host.data_dir.path().join("buffer-control-c-mode.txt");
    // Extend the real interval between emitting a buffer reply and returning
    // from its PSReadLine handler. A reply does not mean the handler returned.
    send_command(
        &mut host.harness,
        &format!(
            "$global:BlueberryOriginalBuffer = ${{function:Send-BlueberryBuffer}}; function global:Send-BlueberryBuffer {{ [IO.File]::WriteAllText({}, [Console]::TreatControlCAsInput.ToString()); & $global:BlueberryOriginalBuffer; [Threading.Thread]::Sleep(250) }}; Write-Output BB_DELAY_READY",
            ps_quote(&mode_file)
        ),
        "BB_DELAY_READY",
    )?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("Write-Output '\r")?;
    let editing = host.harness.event("editing", PTY_TIMEOUT)?;
    ensure!(
        editing["state"] == "continuation",
        "expected continuation: {editing}"
    );
    host.harness.send_text("gi")?;
    request_buffer(&mut host.harness, "gi")?;
    cancel_to_prompt(&mut host.harness)?;
    ensure!(
        fs::read_to_string(mode_file)? == "True",
        "buffer callback changed the editor's Ctrl+C input mode"
    );
    send_command(
        &mut host.harness,
        "Write-Output BB_CANCEL_RECOVERED",
        "BB_CANCEL_RECOVERED",
    )?;
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}

#[test]
fn terminal_beta_multiline_continuation_keeps_safe_context_and_suppresses_unknown_text()
-> Result<()> {
    let mut host = start_host()?;
    for (prefix, tail) in [
        ("Write-Output |", "gi"),
        ("Write-Output (", "Get-Item"),
        ("Write-Output \"", "gi"),
        ("Write-Output '", "gi"),
        ("Write-Output \x60", "gi"),
    ] {
        clear_line(&mut host.harness)
            .with_context(|| format!("clear before continuation {prefix:?}"))?;
        host.harness.send(prefix.as_bytes())?;
        host.harness.send_text("\r")?;
        let editing = host
            .harness
            .event("editing", PTY_TIMEOUT)
            .with_context(|| format!("enter continuation {prefix:?}"))?;
        ensure!(
            editing["state"] == "continuation",
            "Enter did not report a confirmed continuation: {editing}"
        );
        host.harness.send(tail.as_bytes())?;
        let buffer = request_buffer(&mut host.harness, tail)
            .with_context(|| format!("confirm continuation {prefix:?} / {tail:?}"))?;
        let context = buffer["context"]
            .as_object()
            .with_context(|| format!("continuation omitted context: {buffer}"))?;
        ensure!(
            context["complex"] == true,
            "continuation context is not complex: {buffer}"
        );
        ensure!(
            context["suppressed"] == false,
            "safe continuation was suppressed: {buffer}"
        );
        ensure!(
            context["prefix"]
                .as_str()
                .is_some_and(|value| value.ends_with(tail)),
            "continuation prefix did not reach the live cursor: {buffer}"
        );
        cancel_to_prompt(&mut host.harness)
            .with_context(|| format!("cancel continuation {prefix:?}"))?;
    }

    // Here-string body text is intentionally opaque to the adapter.
    clear_line(&mut host.harness)?;
    host.harness.send_text("@\"")?;
    host.harness.send_text("\r")?;
    let editing = host.harness.event("editing", PTY_TIMEOUT)?;
    ensure!(
        editing["state"] == "continuation",
        "here-string Enter did not continue"
    );
    host.harness.send_text("BODY")?;
    let here = request_buffer(&mut host.harness, "BODY")?;
    ensure!(
        here["context"]["suppressed"] == true,
        "here-string body must suppress guessing: {here}"
    );
    cancel_to_prompt(&mut host.harness)?;

    clear_line(&mut host.harness)?;
    host.harness.send_text("# comment text")?;
    let comment = request_buffer(&mut host.harness, "# comment")?;
    ensure!(
        comment["context"]["suppressed"] == true,
        "comment text must suppress guessing: {comment}"
    );
    cancel_to_prompt(&mut host.harness)?;
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}

#[test]
fn terminal_beta_real_buffer_acceptance_preserves_suffix_quotes_and_unicode() -> Result<()> {
    let mut host = start_host()?;

    clear_line(&mut host.harness)?;
    host.harness.send_text("git")?;
    host.harness.send(b"\x1b[D\x1b[D")?;
    let state = request_buffer(&mut host.harness, "git")?;
    ensure!(
        state["line"] == "git" && state["cursor"] == 1,
        "unexpected g|it buffer: {state}"
    );
    select_buffer_candidate(&mut host.harness, "git", 1, "git")?;
    let _ = accept_selected(&mut host.harness)?;
    wait_until(
        &mut host.harness,
        "g|it acceptance",
        PTY_TIMEOUT,
        |screen| {
            screen
                .lines()
                .any(|line| line.trim_end().ends_with("> git"))
        },
    )?;

    clear_line(&mut host.harness)?;
    host.harness.send_text("giXYZ")?;
    host.harness.send(b"\x1b[D\x1b[D\x1b[D")?;
    let state = request_buffer(&mut host.harness, "giXYZ")?;
    ensure!(
        state["line"] == "giXYZ" && state["cursor"] == 2,
        "right-hand fixture buffer/cursor differs: {state}"
    );
    select_buffer_candidate(&mut host.harness, "giXYZ", 2, "git")?;
    let _ = accept_selected(&mut host.harness)?;
    wait_until(
        &mut host.harness,
        "right-hand suffix acceptance",
        PTY_TIMEOUT,
        |screen| screen.contains("> gitXYZ"),
    )?;

    clear_line(&mut host.harness)?;
    host.harness.send_text("Get-ChildItem -Name '中文😀")?;
    let _ = request_buffer(&mut host.harness, "Get-ChildItem -Name '中文😀")?;
    select_candidate(&mut host.harness, "中文😀 文件.txt")?;
    let _ = accept_selected(&mut host.harness)?;
    wait_until(
        &mut host.harness,
        "single quote and Unicode acceptance",
        PTY_TIMEOUT,
        |screen| {
            screen
                .lines()
                .any(|line| line.contains("Get-ChildItem -Name '") && line.contains("文件.txt'"))
        },
    )?;

    // A refreshed menu may legitimately own editor keys immediately after
    // acceptance. Start a fresh prompt for the independent double-quote case
    // instead of making this assertion depend on menu-dismissal timing.
    host.harness.stop()?;
    let mut host = start_host()?;
    host.harness.send_text("Get-ChildItem -Name \"中文😀")?;
    let _ = request_buffer(&mut host.harness, "中文😀")?;
    select_candidate(&mut host.harness, "中文😀 文件.txt")?;
    let _ = accept_selected(&mut host.harness)?;
    wait_until(
        &mut host.harness,
        "double quote and Unicode acceptance",
        PTY_TIMEOUT,
        |screen| {
            screen
                .lines()
                .any(|line| line.contains("Get-ChildItem -Name \"") && line.contains("文件.txt\""))
        },
    )?;

    host.harness.stop()?;
    Ok(())
}

#[test]
fn terminal_tab_accepts_displayed_candidate_after_unpainted_worker_reply() -> Result<()> {
    let mut host = start_host_with_unpainted_reply(true)?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("giXYZ")?;
    host.harness.send(b"\x1b[D\x1b[D\x1b[D")?;
    let _ = request_buffer(&mut host.harness, "giXYZ")?;
    select_candidate(&mut host.harness, "git")?;
    accept_selected(&mut host.harness)?;
    let actual = read_real_buffer(
        &mut host.harness,
        "displayed candidate after late reply",
        "gitXYZ",
        None,
    )?;
    ensure!(
        actual["line"] == "gitXYZ",
        "unseen reply changed the accepted edit: {actual}"
    );
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}

#[test]
fn terminal_beta_native_completion_is_manual_and_uses_the_live_replacement_range() -> Result<()> {
    let mut host = start_host()?;
    send_command(
        &mut host.harness,
        &native_probe_command(&host.native_marker),
        "SS_NATIVE_READY",
    )?;

    clear_line(&mut host.harness)?;
    let line = "Test-BlueberryNative -Value a";
    host.harness.send_text(line)?;
    let buffer = request_buffer(&mut host.harness, "Test-BlueberryNative")?;
    ensure!(
        !host.native_marker.exists(),
        "automatic Rust completion invoked the user native completer: {buffer}"
    );

    // This is the physical Ctrl+Alt+Space event consumed by the configured
    // public native shortcut. The host then writes request.json and emits
    // the adapter's F12,n chord.
    host.harness.send(ctrl_alt_space_records())?;
    let native = host.harness.event("native_completion", PTY_TIMEOUT)?;
    ensure!(
        native["status"] == "ok",
        "manual native completion failed: {native}"
    );
    let native_line = native["line"].as_str().context("native line missing")?;
    let cursor = native["cursor"].as_u64().context("native cursor missing")?;
    let query_start = native_line
        .rfind('a')
        .context("native query suffix missing")?;
    let expected_start = native_line[..query_start].encode_utf16().count() as u64;
    ensure!(
        native["replace_start"] == expected_start && native["replace_end"] == cursor,
        "native completion did not retain its real replacement range: {native}"
    );
    let candidate = native["candidates"]
        .as_array()
        .and_then(|candidates| candidates.first())
        .context("native completion returned no candidates")?;
    ensure!(
        candidate["insert_text"] == "alpha",
        "unexpected native candidate: {native}"
    );
    ensure!(
        candidate["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("native alpha"))
            || candidate["description"]
                .as_str()
                .is_some_and(|description| description.contains("native alpha")),
        "native tooltip was not retained in the candidate details: {native}"
    );
    ensure!(
        fs::read_to_string(&host.native_marker)
            .unwrap_or_default()
            .contains("called"),
        "manual native request did not invoke the current-session completer"
    );
    select_candidate(&mut host.harness, "alpha")?;
    host.harness.send_text("\t")?;
    let applied = host.harness.event("edit_result", PTY_TIMEOUT)?;
    ensure!(
        applied["applied"] == true,
        "native edit was not applied: {applied}"
    );
    let inserted = request_buffer(&mut host.harness, "-Value alpha")?;
    ensure!(
        inserted["line"]
            .as_str()
            .is_some_and(|line| line.trim_end() == "Test-BlueberryNative -Value alpha"),
        "native replacement changed unrelated text: {inserted}"
    );
    host.harness.send_text("\r")?;
    host.harness.event("execute", PTY_TIMEOUT)?;
    host.harness.event("prompt_end", PTY_TIMEOUT)?;
    host.harness.wait_line("NATIVE:alpha", PTY_TIMEOUT)?;
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}

#[test]
fn terminal_history_search_stays_native_until_a_real_edit() -> Result<()> {
    let mut host = start_host()?;
    let wait_history_row = |harness: &mut Harness, expected: &str| -> Result<()> {
        let deadline = Instant::now() + PTY_TIMEOUT;
        loop {
            let screen = harness.screen_snapshot();
            let row = screen
                .rows(0, screen.size().1)
                .nth(screen.cursor_position().0 as usize)
                .unwrap_or_default();
            if row.contains(expected) && harness.viewport_contents().contains("switch_") {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "native search did not reach {expected}"
            );
            let _ = harness.pump(Duration::from_millis(10));
        }
    };
    send_command(
        &mut host.harness,
        "[Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory('git switch main'); [Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory('git switch dev'); [Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory('git status'); Write-Output SEARCH_HISTORY_SEEDED",
        "SEARCH_HISTORY_SEEDED",
    )?;
    host.harness.send(b"\x1b[A")?;
    let until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < until {
        let _ = host.harness.pump(Duration::from_millis(10));
    }
    host.harness.send(b"\x12")?;
    let started = host.harness.event("native_search", PTY_TIMEOUT)?;
    ensure!(started["active"] == true, "native search did not start");
    host.harness.send_text("switch")?;
    wait_history_row(&mut host.harness, "git switch dev")?;
    host.harness.send(b"\x7f")?;
    host.harness.send_text("h")?;
    host.harness.send(b"\x12")?;
    wait_history_row(&mut host.harness, "git switch main")?;
    let until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < until {
        let _ = host.harness.pump(Duration::from_millis(10));
    }
    ensure!(
        !host.harness.viewport_contents().contains("› "),
        "search reopened completion"
    );
    // Ctrl+G aborts the search without executing the recalled command.
    host.harness.send(b"\x07")?;
    let ended = host.harness.event("native_search", PTY_TIMEOUT)?;
    ensure!(
        ended["active"] == false,
        "search restarted instead of continuing"
    );
    host.harness.send(b"\x1b[A")?;
    let until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < until {
        let _ = host.harness.pump(Duration::from_millis(10));
    }
    ensure!(
        !host.harness.viewport_contents().contains("› "),
        "search exit reopened completion"
    );
    host.harness.send(b"\x1b[F\x7f")?;
    wait_until(
        &mut host.harness,
        "completion after post-search deletion",
        PTY_TIMEOUT,
        |screen| screen.contains("› "),
    )?;
    cancel_to_prompt(&mut host.harness)?;
    host.harness.finish(PTY_TIMEOUT)
}

#[test]
fn terminal_history_search_exit_serializes_following_typing_and_delete() -> Result<()> {
    for burst in [
        b"\x07git s".as_slice(),
        b"\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_\x1b[F\x7ft",
    ] {
        let mut host = start_host()?;
        send_command(
            &mut host.harness,
            // PSReadLine 2.0.0 Windows mode does not bind Ctrl+G to Abort.
            // Exercise an explicitly configured abort key, plus the default
            // Escape path below, without assuming the machine's edit mode.
            "Set-PSReadLineKeyHandler -Chord Ctrl+g -Function Abort; [Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory('git st'); Write-Output SEARCH_BURST_SEEDED",
            "SEARCH_BURST_SEEDED",
        )?;
        // Search entry and its first query also arrive in one burst.
        host.harness.send(b"\x1b[A\x12git st")?;
        let started = host.harness.event("native_search", PTY_TIMEOUT)?;
        ensure!(started["active"] == true, "native search did not start");
        wait_until(
            &mut host.harness,
            "burst search query",
            PTY_TIMEOUT,
            |screen| screen.contains("git st_"),
        )?;
        host.harness.send(burst)?;
        let ended = host.harness.event("native_search", PTY_TIMEOUT)?;
        ensure!(ended["active"] == false, "native search did not finish");
        wait_until(
            &mut host.harness,
            "completion after search exit burst",
            PTY_TIMEOUT,
            |screen| screen.contains("› "),
        )?;
        let expected = if burst[0] == 7 { "git s" } else { "git st" };
        read_real_buffer(
            &mut host.harness,
            "post-search burst buffer",
            expected,
            None,
        )?;
        cancel_to_prompt(&mut host.harness)?;
        host.harness.finish(PTY_TIMEOUT)?;
    }
    Ok(())
}

#[test]
fn terminal_history_keeps_workbench_shortcut_available() -> Result<()> {
    let mut host = start_host()?;
    let path = host.data_dir.path().join("Blueberry/commands.toml");
    fs::create_dir_all(path.parent().context("commands directory")?)?;
    fs::write(
        &path,
        "schema_version = 2\n[[favorites]]\nname = 'History Workbench'\ncommand = 'git status'\n",
    )?;
    send_command(
        &mut host.harness,
        "[Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory('git st'); Write-Output WORKBENCH_HISTORY_SEEDED",
        "WORKBENCH_HISTORY_SEEDED",
    )?;
    host.harness.send(b"\x1b[A")?;
    let until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < until {
        let _ = host.harness.pump(Duration::from_millis(10));
    }
    host.harness.send(b"\x1b[112;7u")?;
    wait_until(
        &mut host.harness,
        "workbench during history browsing",
        PTY_TIMEOUT,
        |screen| screen.contains("History Workbench"),
    )?;
    host.harness.send(b"\x1b[112;7u")?;
    let until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < until {
        let _ = host.harness.pump(Duration::from_millis(10));
    }
    ensure!(
        !host.harness.viewport_contents().contains("› "),
        "workbench dismissal reopened completion"
    );
    cancel_to_prompt(&mut host.harness)?;
    host.harness.finish(PTY_TIMEOUT)
}

#[test]
fn terminal_history_native_keys_wait_for_actual_deletion() -> Result<()> {
    let mut host = start_host()?;
    send_command(
        &mut host.harness,
        "[Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory('git sw'); [Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory('git st'); Write-Output HISTORY_SEEDED",
        "HISTORY_SEEDED",
    )?;
    for (key, expected) in [
        (b"\x1b[A".as_slice(), "git st"),
        (b"\x1b[A".as_slice(), "git sw"),
        (b"\x1b[B".as_slice(), "git st"),
    ] {
        host.harness.send(key)?;
        let deadline = Instant::now() + PTY_TIMEOUT;
        loop {
            let screen = host.harness.screen_snapshot();
            let row = screen
                .rows(0, screen.size().1)
                .nth(screen.cursor_position().0 as usize)
                .unwrap_or_default();
            if row.contains(expected) {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "history did not reach {expected}"
            );
            let _ = host.harness.pump(Duration::from_millis(10));
        }
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            let _ = host.harness.pump(Duration::from_millis(10));
        }
        ensure!(
            !host.harness.viewport_contents().contains("› "),
            "history navigation reopened completion"
        );
    }
    for key in [b"\x1b[D".as_slice(), b"\x1b[H", b"\x7f", b"\t", b"\x1b"] {
        host.harness.send(key)?;
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            let _ = host.harness.pump(Duration::from_millis(10));
        }
        ensure!(
            !host.harness.viewport_contents().contains("› "),
            "native key reopened completion: {key:?}"
        );
    }
    host.harness.send(b"\x1b[A")?;
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        let _ = host.harness.pump(Duration::from_millis(10));
    }
    host.harness.send(b"\x1b[F\x7f")?;
    wait_until(
        &mut host.harness,
        "completion after actual deletion",
        PTY_TIMEOUT,
        |screen| screen.contains("› "),
    )?;
    cancel_to_prompt(&mut host.harness)?;
    host.harness.finish(PTY_TIMEOUT)
}

#[test]
fn terminal_beta_paste_and_history_mode_preserve_psreadline_editing() -> Result<()> {
    let mut host = start_host()?;
    send_command(
        &mut host.harness,
        "Write-Output SS_UP_HISTORY",
        "SS_UP_HISTORY",
    )?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("gi")?;
    wait_until(&mut host.harness, "automatic menu", PTY_TIMEOUT, |screen| {
        screen.contains("› ")
    })?;
    host.harness.send_text("\x1b")?;
    wait_until(
        &mut host.harness,
        "completion menu dismissal before history navigation",
        PTY_TIMEOUT,
        |screen| !screen.lines().any(|line| line.contains("› ")),
    )?;
    host.harness.send(b"\x1b[A")?;
    wait_until(
        &mut host.harness,
        "complete PSReadLine history repaint",
        PTY_TIMEOUT,
        |screen| screen.contains("Write-Output SS_UP_HISTORY"),
    )?;
    // Inspect the terminal without injecting a buffer-query key, which would
    // break PSReadLine's consecutive history cursor and is intentionally native
    // while history browsing is active.
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let screen = host.harness.screen_snapshot();
        let row = screen
            .rows(0, screen.size().1)
            .nth(screen.cursor_position().0 as usize)
            .unwrap_or_default();
        if row.contains("Write-Output SS_UP_HISTORY") {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "native history cursor did not reach the recalled command"
        );
        let _ = host.harness.pump(Duration::from_millis(20));
    }
    clear_line(&mut host.harness)?;
    let pasted = "Write-Output '粘贴😀 与空格'";
    host.harness
        .send(format!("\x1b[200~{pasted}\x1b[201~").as_bytes())?;
    let actual = read_real_buffer(&mut host.harness, "bracketed paste", pasted, None)?;
    ensure!(
        actual["line"] == pasted,
        "bracketed paste changed input: {actual}"
    );
    host.harness.send_text("\r")?;
    host.harness.event("execute", PTY_TIMEOUT)?;
    host.harness.event("prompt_end", PTY_TIMEOUT)?;
    host.harness.wait_line("粘贴😀 与空格", PTY_TIMEOUT)?;
    clear_line(&mut host.harness)?;
    let multiline = "Write-Output '第一行😀'\nWrite-Output '第二行😀'";
    host.harness
        .send(format!("\x1b[200~{multiline}\x1b[201~").as_bytes())?;
    let actual = read_real_buffer(
        &mut host.harness,
        "multiline bracketed paste",
        multiline,
        None,
    )?;
    ensure!(
        actual["line"] == multiline,
        "multiline paste executed or changed text before Enter: {actual}"
    );
    host.harness.send_text("\r")?;
    host.harness.event("execute", PTY_TIMEOUT)?;
    host.harness.event("prompt_end", PTY_TIMEOUT)?;
    host.harness.wait_line("第一行😀", PTY_TIMEOUT)?;
    host.harness.wait_line("第二行😀", PTY_TIMEOUT)?;
    clear_line(&mut host.harness)?;
    let clipboard_fixture = host._cwd.path().join("clipboard-fixture.txt");
    fs::write(
        &clipboard_fixture,
        "Get-PnpDevice -PresentOnly |\r\nWhere-Object {$_.InstanceId -like 'PCI\\VEN_15B7*'} |\r\nFormat-List *",
    )?;
    for chunk in [
        "Get-PnpDevice -PresentOnly |\r\n",
        "Where-Object {$_.InstanceId -like 'PCI\\VEN_15B7*'} |\r\n",
        "Format-List *",
    ] {
        host.harness.send(chunk.as_bytes())?;
        std::thread::sleep(Duration::from_millis(50));
    }
    let actual = read_real_buffer(
        &mut host.harness,
        "unmarked Windows Terminal multiline paste",
        "Get-PnpDevice -PresentOnly |\nWhere-Object {$_.InstanceId -like 'PCI\\VEN_15B7*'} |\nFormat-List *",
        None,
    )
    .with_context(|| {
        format!(
            "input metadata: {}",
            fs::read_to_string(host.data_dir.path().join("input-trace.txt")).unwrap_or_default()
        )
    })?;
    ensure!(
        actual["line"]
            == "Get-PnpDevice -PresentOnly |\nWhere-Object {$_.InstanceId -like 'PCI\\VEN_15B7*'} |\nFormat-List *",
        "unmarked multiline paste lost or executed its first line: {actual}; input metadata: {}",
        fs::read_to_string(host.data_dir.path().join("input-trace.txt")).unwrap_or_default()
    );
    fs::remove_file(clipboard_fixture)?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("old selection")?;
    host.harness.send(b"\x01")?;
    host.harness.send(b"\x1b[200~one\r\ntwo\x1b[201~")?;
    let selected = read_real_buffer(
        &mut host.harness,
        "paste replaces selection",
        "one\ntwo",
        None,
    )?;
    ensure!(
        selected["line"] == "one\ntwo",
        "selection paste did not normalize and replace: {selected}"
    );
    host.harness.send(b"\x1a")?;
    wait_until(
        &mut host.harness,
        "paste undo repaint",
        PTY_TIMEOUT,
        |screen| screen.contains("old selection"),
    )?;
    let undone = request_buffer(&mut host.harness, "old selection")?;
    ensure!(
        undone["line"] == "old selection",
        "paste undo changed earlier text: {undone}"
    );
    clear_line(&mut host.harness)?;
    host.harness
        .send(b"\x1b[200~first \x1b[201~\x1b[200~second\x1b[201~")?;
    let queued = read_real_buffer(
        &mut host.harness,
        "consecutive paste order",
        "first second",
        None,
    )?;
    ensure!(
        queued["line"] == "first second",
        "consecutive paste payloads were overwritten: {queued}"
    );
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}

#[test]
fn private_mode_skips_learning_and_history_requests() -> Result<()> {
    let mut host = start_host()?;
    clear_line(&mut host.harness)?;
    host.harness.send_text("gi")?;
    select_candidate(&mut host.harness, "git")?;
    accept_selected(&mut host.harness)?;
    host.harness.send(b"\x1b[112;7u")?;
    let event = host.harness.event("hub_presented", PTY_TIMEOUT)?;
    ensure!(
        event["incomplete"] == false,
        "private workbench is waiting for history"
    );
    // Use the complete toggle chord. A raw ESC byte has no key-up in ConPTY.
    host.harness.send(b"\x1b[112;7u")?;
    wait_until(
        &mut host.harness,
        "workbench closed",
        PTY_TIMEOUT,
        |screen| !screen.contains("工作台"),
    )?;
    clear_line(&mut host.harness)?;
    host.harness.finish(PTY_TIMEOUT)?;
    for path in [
        "probe-usage.json",
        "Blueberry/usage.json",
        "Blueberry/history.json",
    ] {
        ensure!(
            !host.data_dir.path().join(path).exists(),
            "private data written to {path}"
        );
    }
    Ok(())
}

#[test]
fn terminal_beta_learning_records_only_an_applied_edit() -> Result<()> {
    let mut host = start_isolated_host(false, true)?;
    let usage_path = host.data_dir.path().join("Blueberry/usage.json");

    // A stale payload is consumed and rejected before Replace is called. It
    // must not create a learning entry.
    if std::env::var("BLUEBERRY_TEST_TRANSPORT").as_deref() != Ok("pipe") {
        fs::write(
            &host.edit_path,
            serde_json::to_vec(&json!({
                "id": "stale-edit",
                "expectedLine": "different",
                "expectedCursor": 2,
                "start": 0,
                "length": 2,
                "text": "git"
            }))?,
        )?;
        host.harness.send(&protocol_chord('a'))?;
        let rejected = host.harness.event("error", PTY_TIMEOUT)?;
        ensure!(
            rejected["code"] == "edit_payload_rejected",
            "unexpected rejection: {rejected}"
        );
        wait_absent(&mut host.harness, &host.edit_path, "rejected edit payload")?;
    }
    if usage_path.exists() {
        let value: Value = serde_json::from_slice(&fs::read(&usage_path)?)?;
        ensure!(
            value["entries"]
                .as_object()
                .is_none_or(|entries| entries.is_empty()),
            "rejected edit changed local learning: {value}"
        );
    }

    clear_line(&mut host.harness)?;
    host.harness.send_text("gi")?;
    select_candidate(&mut host.harness, "git")?;
    host.harness.send_text("\t")?;
    let value = usage_snapshot(&mut host)?;
    let raw = fs::read_to_string(&usage_path)?;
    ensure!(
        !raw.contains("git") && !raw.contains(host._cwd.path().to_string_lossy().as_ref()),
        "learning file contains command or project text: {value}"
    );
    ensure!(
        value["entries"]
            .as_object()
            .is_some_and(|entries| !entries.is_empty()),
        "successful applied edit did not create a learning entry: {value}"
    );
    host.harness.finish(PTY_TIMEOUT)?;
    Ok(())
}
