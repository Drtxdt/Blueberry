#![cfg(windows)]

use anyhow::{Context, Result, bail, ensure};
use blueberry::{config, probe::Harness};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::{TempDir, tempdir};

const PTY_TIMEOUT: Duration = Duration::from_secs(20);

#[path = "support/console_snapshot.rs"]
mod console_snapshot;

#[test]
#[ignore = "read-only console snapshot helper invoked by resize regressions"]
fn console_snapshot_helper() -> Result<()> {
    console_snapshot::write_attached()
}

fn has_border_width(screen: &str, width: usize) -> bool {
    screen.lines().any(|line| {
        line.find('╭')
            .zip(line.rfind('╮'))
            .is_some_and(|(start, end)| line[start..end].chars().count() + 1 == width)
    })
}

fn current_editor_region(screen: &str) -> Option<&str> {
    // Resize can retain earlier output above the current prompt. Assertions
    // about the active menu must not treat that history as its candidate list.
    if let Some(offset) = screen.rfind("\nPS ") {
        Some(&screen[offset + 1..])
    } else {
        screen.starts_with("PS ").then_some(screen)
    }
}

fn has_current_menu(screen: &str, marker: &str, width: usize) -> bool {
    current_editor_region(screen)
        .is_some_and(|current| current.contains(marker) && has_border_width(current, width))
}

#[test]
fn active_menu_observation_excludes_history_but_keeps_current_candidates() {
    let screen = "PS old> gi\n│› ≈ gi 命令别名│\nPS new> git\n╭────╮\n│› ⌘ git │\n╰────╯";
    let current = current_editor_region(screen).unwrap();
    assert!(current.contains("PS new> git"));
    assert!(current.contains("⌘ git "));
    assert!(!current.contains("≈ gi "));
    let current_alias = "PS new> gi\n╭────╮\n│› ≈ gi 命令别名│\n╰────╯";
    assert!(
        current_editor_region(current_alias)
            .unwrap()
            .contains("≈ gi ")
    );
    assert!(current_editor_region("no active prompt").is_none());
    assert!(assert_no_old_menu_above_prompt(&serde_json::json!({"screen":screen})).is_err());
    assert!(assert_no_old_menu_above_prompt(&serde_json::json!({"screen":current_alias})).is_ok());
    assert!(
        assert_no_old_menu_above_prompt(&serde_json::json!({"screen":"no active prompt"})).is_err()
    );
    // A resized menu can arrive before PSReadLine finishes repainting its
    // prompt. Its border alone is not a completed native frame.
    let menu_without_prompt = "╭────╮\n│⌘ git │\n╰────╯";
    assert!(!has_current_menu(menu_without_prompt, "⌘ git ", 6));
    assert!(has_current_menu(
        &format!("PS new> gi\n{menu_without_prompt}"),
        "⌘ git ",
        6
    ));
    assert!(!has_current_menu(
        &format!("{menu_without_prompt}\nPS new> gi"),
        "⌘ git ",
        6
    ));
}

// Reflowing the text alone can leave the caret on the previous physical
// row. Check both against the same snapshot, including a wrapped prompt.
fn has_resized_edit(screen: &str, cursor: &serde_json::Value, prompt: &str, columns: u16) -> bool {
    let Some(y) = cursor[1].as_u64() else {
        return false;
    };
    // The last character can occupy the rightmost cell. In that case
    // the caret is on the following blank row. It may also split "gi".
    let width = usize::from(columns);
    if width == 0 || !prompt.is_ascii() || cursor[0] != prompt.len() % width {
        return false;
    }
    let Some(start) = (y as usize).checked_sub(prompt.len() / width) else {
        return false;
    };
    let mut lines = screen.lines().skip(start);
    for part in prompt.as_bytes().chunks(width) {
        let Some(line) = lines.next() else {
            return false;
        };
        if !line.as_bytes().starts_with(part)
            || !line.as_bytes()[part.len()..].iter().all(|&b| b == b' ')
        {
            return false;
        }
    }
    if prompt.len().is_multiple_of(width)
        && !lines
            .next()
            .is_some_and(|line| line.trim_matches(' ').is_empty())
    {
        return false;
    }
    let editor: String = screen.lines().take_while(|s| !s.contains('╭')).collect();
    editor.trim_end().ends_with(prompt) && editor.matches(prompt).count() == 1
}

#[test]
fn resized_edit_requires_the_original_prompt_and_current_caret() {
    let prompt = format!("PS {}:\\> gi", "p".repeat(48));
    let wrapped = format!("{}\n{}\n╭──╮", &prompt[..40], &prompt[40..]);
    let at = |screen: &str, col, row, width| {
        has_resized_edit(screen, &serde_json::json!([col, row]), &prompt, width)
    };
    assert!(at(&wrapped, 17, 1, 40));
    assert!(!at(&wrapped, 17, 0, 40));
    assert!(at(&prompt, 57, 0, 95));
    assert!(!at(&prompt, 17, 0, 95));
    assert!(!at(&format!("{prompt}\n{prompt}"), 57, 1, 95));
    let split = format!("{}\ni\n╭──╮", &prompt[..56]);
    assert!(at(&split, 1, 1, 56));
    assert!(!at(&split, 1, 0, 56));
    assert!(!at(&split, 2, 1, 56));
    let margin = format!("{prompt}\n   \n╭──╮");
    assert!(at(&margin, 0, 1, 57));
    assert!(!at(&margin, 0, 0, 57));
    assert!(!at(&format!("{prompt}\ni\n╭──╮"), 0, 1, 57));
    assert!(!at(&format!("{prompt}\n╭──╮"), 0, 1, 57));
    let mut overwritten = prompt.clone();
    overwritten.replace_range(15..17, "gi");
    assert!(!at(&overwritten, 17, 0, 95));
    assert!(!at(&overwritten, 57, 0, 95));
}

#[test]
#[ignore = "requires frozen CI EXE and native history observer DLL"]
fn nested_resize_preserves_native_unicode_and_truecolor_history() -> Result<()> {
    let cwd = tempdir()?;
    std::fs::write(cwd.path().join("git.cmd"), b"@echo off\r\n")?;
    let expected = format!("RGB-HISTORY-中🚀é{}", "x".repeat(150));
    let setup = cwd.path().join("history.ps1");
    std::fs::write(
        &setup,
        format!(
            "\u{feff}[IO.File]::WriteAllText(($PSScriptRoot+'\\shell.pid'),[string]$PID); $d='p'*48; $null=New-PSDrive -Name $d -PSProvider FileSystem -Root $PWD.Path; Set-Location ($d+':'); $e=[char]27; [Console]::Write(\"${{e}}[38;2;123;45;67m${{e}}[48;2;23;89;145m{expected}${{e}}[0m`r`n\"); 1..40 | ForEach-Object {{ 'HISTORY-SENTINEL' }}\r\n"
        ),
    )?;
    // Release builds never export buffer or prompt events to the outer
    // terminal. Keep the stronger wire checks for our own debug build.
    let probe = cfg!(debug_assertions) && std::env::var_os("BLUEBERRY_TEST_PRODUCT_EXE").is_none();
    let mut host = start_nested_host(cwd.path(), probe)?;
    let wait_for_edit = |harness: &mut Harness, expected: &str| {
        if probe {
            return wait_for_editor_line(harness, expected);
        }
        let suffix = format!("> {expected}");
        wait_until(harness, "visible editor line", |screen| {
            current_editor_region(screen).is_some_and(|region| {
                let edit: String = region
                    .lines()
                    .take_while(|line| !line.contains('\u{256d}'))
                    .map(str::trim_end)
                    .collect();
                edit.ends_with(&suffix)
            })
        })
    };
    host.harness.send_text(". .\\history.ps1")?;
    wait_for_edit(&mut host.harness, ". .\\history.ps1")?;
    host.harness.send_text("\r")?;
    // The fixture deliberately scrolls the previous prompt out of the viewport.
    // Visible prompt counts cannot be used as a monotonically increasing clock.
    let event = if probe {
        Some(host.harness.event("prompt_end", PTY_TIMEOUT)?)
    } else {
        None
    };
    let prefix = format!("PS {}:\\>", "p".repeat(48));
    wait_until(&mut host.harness, "history fixture prompt", |screen| {
        screen
            .lines()
            .last()
            .is_some_and(|line| line.trim() == prefix)
    })?;
    let shell_pid: u32 = std::fs::read_to_string(cwd.path().join("shell.pid"))?
        .trim()
        .parse()?;
    ensure!(shell_pid > 0);
    if let Some(event) = event {
        ensure!(event["pid"] == shell_pid, "unexpected shell PID");
    }
    let colors = [
        3,
        123 | (45 << 8) | (67 << 16),
        3,
        23 | (89 << 8) | (145 << 16),
    ];
    let before = host.harness.native_history()?;
    let row = before
        .lines()
        .position(|line| line.starts_with("RGB-HISTORY-"))
        .context("native history fixture missing")?;
    ensure!(host.harness.native_cell_colors(row as u32, 0)? == colors);
    std::fs::write(host._data_dir.path().join("history-before.txt"), &before)?;
    host.harness.send_text("gi")?;
    host.harness.wait_text("⌘ git ", PTY_TIMEOUT)?;
    let prompt = format!("PS {}:\\> gi", "p".repeat(48));
    // Keep the original rapid sequence. Then repeat it with an independent
    // assertion on the child console. A reflowed outer frame can look ready
    // while PSReadLine is still repainting the prompt at the old column.
    for pass in ["resize", "settled"] {
        for (rows, columns) in [(12, 40), (28, 95), (18, 60)] {
            host.harness.resize(rows, columns)?;
            let size = (rows.into(), columns.into());
            let child = if pass == "resize" {
                format!("shell-{rows}-{columns}.json")
            } else {
                format!("shell-{pass}-{rows}-{columns}.json")
            };
            let observed = wait_native_frame(
                &mut host,
                None,
                &format!("{pass}-{rows}-{columns}.json"),
                size,
                |screen, cursor| {
                    has_resized_edit(screen, cursor, &prompt, columns)
                        && has_current_menu(screen, "⌘ git ", columns as usize - 1)
                },
            );
            if pass == "resize" || observed.is_err() {
                console_snapshot::capture_pid(
                    &mut host.harness,
                    shell_pid,
                    &host._data_dir.path().join(&child),
                )?;
            }
            observed?;
            if pass == "settled" {
                wait_native_frame(
                    &mut host,
                    Some(shell_pid),
                    &child,
                    size,
                    |screen, cursor| has_resized_edit(screen, cursor, &prompt, columns),
                )?;
            }
        }
    }
    for (pass, columns) in [
        ("filled", 57),
        ("filled-wide", 95),
        ("split", 56),
        ("split-wide", 95),
        ("margin", 55),
        ("margin-wide", 95),
        ("restored", 60),
    ] {
        let rows = if columns == 60 { 18 } else { 24 };
        let size = (rows.into(), columns.into());
        host.harness.resize(rows, columns)?;
        wait_native_frame(
            &mut host,
            Some(shell_pid),
            &format!("shell-boundary-{pass}.json"),
            size,
            |screen, cursor| has_resized_edit(screen, cursor, &prompt, columns),
        )?;
        wait_native_frame(
            &mut host,
            None,
            &format!("boundary-{pass}.json"),
            size,
            |screen, cursor| {
                has_resized_edit(screen, cursor, &prompt, columns)
                    && has_current_menu(screen, "⌘ git ", columns as usize - 1)
            },
        )?;
    }
    host.harness.send_text("\x1b")?;
    wait_until(&mut host.harness, "dismissed native menu", |screen| {
        !screen.contains("⌘ git ")
    })?;
    console_snapshot::capture(
        &mut host.harness,
        &host._data_dir.path().join("dismissed.json"),
    )?;
    let after = host.harness.native_history()?;
    std::fs::write(host._data_dir.path().join("history-after.txt"), &after)?;
    let row = after
        .lines()
        .position(|line| line.starts_with("RGB-HISTORY-"))
        .context("native history disappeared after resize")?;
    let actual_colors = host.harness.native_cell_colors(row as u32, 0)?;
    std::fs::write(
        host._data_dir.path().join("history-observer.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "observer": host.harness.native_observer_identity(),
            "colors": actual_colors,
            "expected_colors": colors,
        }))?,
    )?;
    ensure!(actual_colors == colors, "native history RGB changed");
    ensure!(
        after
            .lines()
            .map(str::trim_end)
            .collect::<String>()
            .contains(&expected),
        "native history Unicode or soft wrapping changed"
    );
    clear_line_and_send(&mut host.harness, b"git st", "completion after resize")?;
    wait_for_edit(&mut host.harness, "git st")?;
    host.harness.wait_text("status", PTY_TIMEOUT)?;
    wait_native_screen(&mut host, "git-st-status.json", (18, 60), |screen| {
        current_editor_region(screen).is_some_and(|region| {
            let edit: String = region
                .lines()
                .take_while(|line| !line.contains('╭'))
                .collect();
            edit.trim_end().ends_with("> git st")
                && region
                    .lines()
                    .any(|line| line.contains('│') && line.contains("status"))
        })
    })?;
    host.harness.stop()?;
    Ok(())
}

struct RunningHost {
    harness: Harness,
    // Keep the data directory alive until the host process has exited. The
    // host writes its integration script, command cache, and edit file here.
    _data_dir: TempDir,
}

fn wait_native_screen(
    host: &mut RunningHost,
    name: &str,
    size: (u64, u64),
    matches: impl Fn(&str) -> bool,
) -> Result<serde_json::Value> {
    wait_native_frame(host, None, name, size, |screen, _| matches(screen))
}

fn wait_native_frame(
    host: &mut RunningHost,
    child: Option<u32>,
    name: &str,
    size: (u64, u64),
    matches: impl Fn(&str, &serde_json::Value) -> bool,
) -> Result<serde_json::Value> {
    let path = host._data_dir.path().join(name);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(pid) = child {
            console_snapshot::capture_pid(&mut host.harness, pid, &path)?;
        } else {
            console_snapshot::capture(&mut host.harness, &path)?;
        }
        let actual: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        if actual["height"] == size.0
            && actual["width"] == size.1
            && matches(
                actual["screen"].as_str().unwrap_or_default(),
                &actual["cursor"],
            )
        {
            return Ok(actual);
        }
        ensure!(
            Instant::now() < deadline,
            "native screen did not satisfy {name}: {actual}"
        );
        let _ = host.harness.pump(Duration::from_millis(20));
    }
}

fn assert_no_old_menu_above_prompt(actual: &serde_json::Value) -> Result<()> {
    let screen = actual["screen"].as_str().context("native screen missing")?;
    let current = current_editor_region(screen).context("native prompt missing")?;
    let history = &screen[..screen.len() - current.len()];
    ensure!(
        !history
            .lines()
            .any(|line| line.contains('│') && (line.contains('⌘') || line.contains('≈'))),
        "historical candidate residue in native console: {actual}"
    );
    Ok(())
}

impl Drop for RunningHost {
    fn drop(&mut self) {
        let _ = self.harness.save_evidence(self._data_dir.path());
        let _ = console_snapshot::capture(
            &mut self.harness,
            &self._data_dir.path().join("native-final.json"),
        );
    }
}

#[test]
fn host_reloads_context_descriptions_and_applies_the_same_real_buffer() -> Result<()> {
    let cwd = tempdir()?;
    std::fs::write(
        cwd.path().join("git.cmd"),
        b"@echo off\r\necho GIT_ARGS:%*\r\n",
    )?;
    let mut host = start_host(cwd.path())?;
    host.harness.send_text("git log --o")?;
    host.harness.wait_text("每条提交显示为一行", PTY_TIMEOUT)?;
    let config_path = host._data_dir.path().join("config.toml");
    let mut settings = config::Config::default();
    settings
        .descriptions
        .insert("git log --oneline".into(), "自定义精简历史".into());
    std::fs::write(&config_path, toml::to_string(&settings)?)?;
    // CSI-u preserves Ctrl+Alt through Windows Server 2022 ConPTY.
    let reload = b"\x1b[114;7u";
    host.harness.send(reload)?;
    host.harness.wait_text("自定义精简历史", PTY_TIMEOUT)?;
    settings
        .descriptions
        .insert("git log --oneline".into(), "更新后的中文说明".into());
    std::fs::write(&config_path, toml::to_string(&settings)?)?;
    host.harness.send(reload)?;
    host.harness.wait_text("更新后的中文说明", PTY_TIMEOUT)?;
    // Invalid reload preserves the last usable settings and current text.
    std::fs::write(&config_path, "[descriptions]\n\"git\" = \"\"\n")?;
    host.harness.send(reload)?;
    host.harness
        .wait_text("配置无效，保留上次有效设置", PTY_TIMEOUT)?;
    host.harness.send_text("\t")?;
    wait_until(
        &mut host.harness,
        "reloaded completion accepted",
        |screen| {
            screen
                .lines()
                .any(|line| line.trim_end().ends_with("> git log --oneline"))
        },
    )?;
    let previous_prompt_count = prompt_count(&host.harness.contents());
    host.harness.send_text("\r")?;
    wait_for_line(
        &mut host.harness,
        "GIT_ARGS:log --oneline",
        "actual accepted argument execution",
    )?;
    wait_for_next_prompt(
        &mut host.harness,
        previous_prompt_count,
        "prompt before inline choice",
    )?;
    host.harness.send_text("git status --ignored=mat")?;
    host.harness.wait_text("--ignored=matching", PTY_TIMEOUT)?;
    host.harness.send_text("\t")?;
    wait_until(&mut host.harness, "inline value accepted", |screen| {
        screen
            .lines()
            .any(|line| line.trim_end().ends_with("> git status --ignored=matching"))
    })?;
    host.harness.send_text("\r")?;
    wait_for_line(
        &mut host.harness,
        "GIT_ARGS:status --ignored=matching",
        "actual inline value execution",
    )?;
    host.harness.stop()?;
    Ok(())
}

fn start_host(cwd: &Path) -> Result<RunningHost> {
    start_nested_host(cwd, true)
}

fn start_nested_host(cwd: &Path, probe: bool) -> Result<RunningHost> {
    let evidence = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/nested-terminal-evidence");
    std::fs::create_dir_all(&evidence)?;
    let mut data_dir = tempfile::Builder::new()
        .prefix("host-")
        .tempdir_in(&evidence)?;
    data_dir.disable_cleanup(true);
    eprintln!("host evidence: {}", data_dir.path().display());
    let config_path = data_dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        config::example().replace("icon_style = \"nerd\"", "icon_style = \"unicode\""),
    )
    .context("write test config")?;
    let program = std::env::var_os("BLUEBERRY_TEST_PRODUCT_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_blueberry")));
    let transport = std::env::var("BLUEBERRY_TEST_TRANSPORT").unwrap_or_else(|_| "osc".into());
    ensure!(matches!(transport.as_str(), "osc" | "pipe"));
    std::fs::write(
        data_dir.path().join("fixture.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "executable": program,
            "executable_sha256": blueberry::metrics::executable_sha256(&program)?,
            "shell": std::env::var("BLUEBERRY_TEST_SHELL").ok(),
            "editor": std::env::var("BLUEBERRY_TEST_PSREADLINE_MODULE").ok(),
            "requested_transport": transport,
            "private_events": probe,
            "trace": std::env::var_os("BLUEBERRY_TEST_HOST_TRACE").is_some(),
        }))?,
    )?;
    let inherited_path = std::env::var_os("PATH").unwrap_or_default();
    let mut args = vec![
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
    ];
    if std::env::var_os("BLUEBERRY_TEST_HOST_TRACE").is_some() {
        args.extend([
            "--trace".to_owned(),
            data_dir
                .path()
                .join("trace.jsonl")
                .to_string_lossy()
                .into_owned(),
        ]);
    }

    // Put a deterministic git.cmd first in PATH. CommandIndex labels PATH
    // entries as Executable, which gives this test a stable completion row
    // without relying on a particular Git installation.
    let mut paths = vec![cwd.to_owned()];
    paths.extend(std::env::split_paths(&inherited_path));
    let path = std::env::join_paths(paths).context("construct test PATH")?;
    let token = format!("host-test-{}", uuid::Uuid::new_v4());
    let mut env = BTreeMap::from([
        ("PATH".to_owned(), path.to_string_lossy().into_owned()),
        ("PATHEXT".to_owned(), ".COM;.EXE;.BAT;.CMD".to_owned()),
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("NO_COLOR".to_owned(), "1".to_owned()),
        ("BLUEBERRY_NO_HISTORY".to_owned(), "1".to_owned()),
    ]);
    if probe {
        env.insert("BLUEBERRY_PROBE_TOKEN".to_owned(), token.clone());
    }
    if std::env::var("BLUEBERRY_TEST_OVERLAY_AUDIT").as_deref() == Ok("1") {
        env.insert(
            "BLUEBERRY_TEST_OVERLAY_AUDIT".into(),
            data_dir
                .path()
                .join("overlay-ownership.jsonl")
                .to_string_lossy()
                .into_owned(),
        );
    }
    let mut harness = Harness::start(&program, &args, cwd, &env, token)
        .with_context(|| format!("start {}", program.display()))?;
    harness
        .wait_text("PS ", PTY_TIMEOUT)
        .context("wait for the initial PowerShell prompt")?;
    if probe {
        harness.event("prompt_end", PTY_TIMEOUT)?;
        let capabilities = harness
            .capabilities()
            .context("missing adapter capabilities")?;
        ensure!(
            capabilities["transport"] == transport,
            "requested {transport} transport was not active: {capabilities}"
        );
    }
    // Status is written asynchronously under the session directory, not on the
    // terminal stream. Wait on that file independently of terminal arrivals.
    let deadline = Instant::now() + PTY_TIMEOUT;
    let status = loop {
        let status = std::fs::read_dir(data_dir.path())?
            .flatten()
            .find_map(|entry| {
                let bytes = std::fs::read(entry.path().join("adapter.json")).ok()?;
                serde_json::from_slice::<serde_json::Value>(&bytes).ok()
            });
        if let Some(status) = status {
            break status;
        }
        ensure!(Instant::now() < deadline, "Missing nested adapter status");
        std::thread::sleep(Duration::from_millis(5));
    };
    ensure!(
        status["conpty"]["mode"] == "pinned"
            && status["conpty"]["sha256"] == blueberry::conpty::build_identity()["sha256"],
        "Nested ConPTY identity mismatch: {status}"
    );
    ensure!(
        status["host_mode"] == "nested" && status["transport"] == transport,
        "unexpected nested transport"
    );
    if !probe {
        ensure!(status["ready"] == true && status["psreadline"] == true);
    }
    std::fs::write(
        data_dir.path().join("initial-adapter.json"),
        serde_json::to_vec_pretty(&status)?,
    )?;
    Ok(RunningHost {
        harness,
        _data_dir: data_dir,
    })
}

fn wait_until(
    harness: &mut Harness,
    description: &str,
    predicate: impl FnMut(&str) -> bool,
) -> Result<()> {
    wait_until_for(harness, description, PTY_TIMEOUT, predicate)
}

fn wait_until_for(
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

fn prompt_count(contents: &str) -> usize {
    contents.match_indices("PS ").count()
}

fn wait_for_next_prompt(
    harness: &mut Harness,
    previous_count: usize,
    description: &str,
) -> Result<()> {
    wait_until(harness, description, |contents| {
        prompt_count(contents) > previous_count
            && contents.lines().last().is_some_and(|line| {
                line.trim_start().starts_with("PS ") && line.trim_end().ends_with('>')
            })
    })?;
    harness.event("prompt_end", PTY_TIMEOUT)?;
    Ok(())
}

fn line_is_present(contents: &str, expected: &str) -> bool {
    contents
        .lines()
        .any(|line| line.trim_end_matches([' ', '\r']) == expected)
}

fn wait_for_line(harness: &mut Harness, expected: &str, description: &str) -> Result<()> {
    wait_until(harness, description, |contents| {
        line_is_present(contents, expected)
    })
}

fn clear_line_and_send(harness: &mut Harness, command: &[u8], description: &str) -> Result<()> {
    let mut bytes = Vec::with_capacity(command.len() + 2);
    // Ctrl+A + Backspace is the Windows PSReadLine clear-line sequence used
    // by the host tests. Ctrl+U is not a clear-line binding in Windows mode.
    bytes.extend_from_slice(b"\x01\x7f");
    bytes.extend_from_slice(command);
    harness
        .send(&bytes)
        .with_context(|| format!("send {description}"))
}

fn run_and_wait_for_output(
    harness: &mut Harness,
    command: &[u8],
    marker: &str,
    description: &str,
) -> Result<()> {
    let previous_prompt_count = prompt_count(&harness.contents());
    let body = command
        .strip_suffix(b"\r")
        .context("test command must end in Enter")?;
    clear_line_and_send(harness, body, description)?;
    let typed = String::from_utf8_lossy(body);
    wait_for_editor_line(harness, typed.as_ref())?;
    harness.send_text("\r")?;
    wait_for_line(harness, marker, &format!("{description} output"))?;
    wait_for_next_prompt(
        harness,
        previous_prompt_count,
        "PowerShell prompt after command",
    )
}

fn wait_for_editor_line(harness: &mut Harness, expected: &str) -> Result<()> {
    harness.send(b"\x1b[32;5u")?;
    let deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out reading editor line {expected}");
        }
        let buffer = harness.event("buffer", remaining)?;
        if buffer["line"].as_str() == Some(expected) {
            return Ok(());
        }
    }
}

#[test]
fn host_conpty_menu_accepts_options_restores_screen_and_keeps_control_keys_out() -> Result<()> {
    let cwd = tempdir().context("create completion cwd")?;
    std::fs::write(
        cwd.path().join("git.cmd"),
        b"@echo off\r\necho deterministic git placeholder\r\necho GIT_ARGS:%*\r\n",
    )
    .context("create deterministic git command")?;
    std::fs::write(cwd.path().join("中文文件.txt"), b"blueberry unicode test")
        .context("create Chinese completion candidate")?;
    std::fs::write(cwd.path().join("😀 file.txt"), b"blueberry emoji test")
        .context("create emoji completion candidate")?;

    let mut host = start_host(cwd.path())?;

    // Command completion: gi should show the deterministic executable and Tab
    // should replace the complete token with git. The overlay is gone once
    // the underlying screen contains the accepted line and its description is
    // no longer present.
    host.harness.send_text("gi")?;
    host.harness
        .wait_text("⌘ git ", PTY_TIMEOUT)
        .context("wait for git executable completion")?;
    host.harness
        .wait_text("≈ gi ", PTY_TIMEOUT)
        .context("wait for the current session's gi alias")?;
    ensure!(
        host.harness.contents().contains("git"),
        "git candidate did not appear; screen:\n{}",
        host.harness.contents()
    );
    // An alias arriving in a later snapshot must not steal the selected Git
    // candidate. If it was present in the initial frame, navigate past it.
    if !host.harness.viewport_contents().contains("› ⌘ git ") {
        host.harness.send(b"\x1b[B")?;
        wait_until(&mut host.harness, "selected Git candidate", |screen| {
            screen.contains("› ⌘ git ")
        })?;
    }
    host.harness.send_text("\t")?;
    wait_until(
        &mut host.harness,
        "accepted git row without menu",
        |contents| contents.contains("git") && !contents.contains("⌘ git "),
    )?;

    // Execute the accepted candidate itself. If Tab had left `gi` in the
    // buffer, this deterministic command would not produce its marker.
    let previous_prompt_count = prompt_count(&host.harness.contents());
    host.harness.send_text("\r")?;
    wait_for_line(
        &mut host.harness,
        "deterministic git placeholder",
        "deterministic git command output",
    )?;
    wait_for_next_prompt(
        &mut host.harness,
        previous_prompt_count,
        "prompt after accepted git command",
    )?;

    // Option completion uses the static pwsh specification. Esc must erase
    // the menu while preserving the underlying, still-editable command line.
    clear_line_and_send(&mut host.harness, b"pwsh -", "pwsh option query")?;
    host.harness
        .wait_text("-Command", PTY_TIMEOUT)
        .context("wait for pwsh option completion")?;
    host.harness.send_text("\x1b")?;
    wait_until(&mut host.harness, "option menu dismissal", |contents| {
        contents.contains("pwsh -") && !contents.contains("-Command")
    })?;
    run_and_wait_for_output(
        &mut host.harness,
        b"Write-Output BLUEBERRY_HOST_ESC_OK\r",
        "BLUEBERRY_HOST_ESC_OK",
        "post-Esc command",
    )?;

    // A UTF-8 path token should produce a real filesystem completion. Escape
    // then restores the line containing the Chinese query without leaving the
    // candidate row on the terminal.
    clear_line_and_send(
        &mut host.harness,
        "Get-ChildItem 中".as_bytes(),
        "Chinese filesystem query",
    )?;
    host.harness
        .wait_text("中文文件.txt", PTY_TIMEOUT)
        .context("wait for Chinese filesystem completion")?;
    host.harness.send_text("\x1b")?;
    wait_until(&mut host.harness, "Chinese menu dismissal", |contents| {
        contents.contains("Get-ChildItem 中") && !contents.contains("中文文件.txt")
    })?;

    // Complete an emoji filename in a filesystem cmdlet. The path candidate
    // is quoted because its name contains a space; executing the accepted
    // command prints the filename as its own output line. This exercises the
    // complete UTF-16 surrogate pair at the host boundary.
    let unicode_query = "Get-ChildItem -Name 😀";
    clear_line_and_send(
        &mut host.harness,
        unicode_query.as_bytes(),
        "emoji filesystem query",
    )?;
    host.harness
        .wait_text("😀 file.txt", PTY_TIMEOUT)
        .context("wait for emoji filesystem completion")?;
    wait_until(&mut host.harness, "emoji candidate row", |contents| {
        contents.contains("😀 file.txt") && contents.contains("□ 😀 file.txt")
    })?;
    host.harness.send_text("\t")?;
    wait_until(
        &mut host.harness,
        "quoted emoji candidate acceptance",
        |contents| {
            contents.lines().any(|line| {
                line.trim_end()
                    .ends_with("Get-ChildItem -Name \"😀 file.txt\"")
            })
        },
    )?;
    let previous_prompt_count = prompt_count(&host.harness.contents());
    host.harness.send_text("\r")?;
    wait_for_line(&mut host.harness, "😀 file.txt", "emoji completion output")?;
    wait_for_next_prompt(
        &mut host.harness,
        previous_prompt_count,
        "prompt after emoji completion",
    )?;

    // Leave a Unicode query in the editable buffer, dismiss its menu, then
    // clear that line with the Windows PSReadLine Ctrl+A/Backspace binding.
    // The following marker proves the stale emoji text was actually removed.
    let unicode_clear_query = "Write-Output .\\😀";
    clear_line_and_send(
        &mut host.harness,
        unicode_clear_query.as_bytes(),
        "emoji clear query",
    )?;
    wait_until(
        &mut host.harness,
        "emoji clear-query completion",
        |contents| {
            contents.contains(unicode_clear_query)
                && contents.contains("😀 file.txt")
                && contents.contains("□ 😀 file.txt")
        },
    )?;
    host.harness.send_text("\x1b")?;
    wait_until(
        &mut host.harness,
        "emoji clear-query menu dismissal",
        |contents| contents.contains(unicode_clear_query) && !contents.contains("□ 😀 file.txt"),
    )?;
    run_and_wait_for_output(
        &mut host.harness,
        b"Write-Output BLUEBERRY_UNICODE_CLEAR_OK\r",
        "BLUEBERRY_UNICODE_CLEAR_OK",
        "Unicode clear-line command",
    )?;

    // Git's --oneline belongs to log/show. Read the actual shell buffer after
    // Tab so a visually correct menu cannot hide a failed replacement.
    clear_line_and_send(&mut host.harness, b"git log --o", "git log option")?;
    host.harness.wait_text("--oneline", PTY_TIMEOUT)?;
    host.harness.send_text("\t")?;
    wait_until(&mut host.harness, "accepted git log option", |contents| {
        contents
            .lines()
            .any(|line| line.trim_end().ends_with("> git log --oneline"))
            && !contents.contains("− --oneline")
    })?;
    let previous_prompt_count = prompt_count(&host.harness.contents());
    host.harness.send_text("\r")?;
    wait_for_line(
        &mut host.harness,
        "GIT_ARGS:log --oneline",
        "actual accepted Git arguments",
    )?;
    wait_for_next_prompt(
        &mut host.harness,
        previous_prompt_count,
        "prompt after Git arguments",
    )?;
    run_and_wait_for_output(
        &mut host.harness,
        b"Write-Output BLUEBERRY_CONTEXT_OK\r",
        "BLUEBERRY_CONTEXT_OK",
        "post-option buffer clear",
    )?;

    // Run an actual child process after the Unicode interaction. Its marker
    // is intentionally unique so a leaked F12 sequence cannot be mistaken for
    // successful command output.
    std::fs::write(
        cwd.path().join("blueberry-readline.cmd"),
        b"@echo off\r\necho READ_READY\r\nset /p \"line=\"\r\necho RECEIVED:%line%\r\n",
    )
    .context("create interactive external command")?;
    let previous_prompt_count = prompt_count(&host.harness.contents());
    clear_line_and_send(
        &mut host.harness,
        b"cmd.exe /d /c blueberry-readline.cmd",
        "interactive external command",
    )?;
    wait_for_editor_line(&mut host.harness, "cmd.exe /d /c blueberry-readline.cmd")?;
    host.harness.send_text("\r")?;
    wait_for_line(
        &mut host.harness,
        "READ_READY",
        "external command readiness",
    )?;
    host.harness.send_text("hello\r")?;
    wait_for_line(
        &mut host.harness,
        "RECEIVED:hello",
        "external command input",
    )?;
    wait_for_next_prompt(
        &mut host.harness,
        previous_prompt_count,
        "prompt after external command",
    )?;

    // Resize while the overlay is visible. A narrow frame hides descriptions
    // but keeps the candidate usable; restoring a wider frame redraws them.
    clear_line_and_send(&mut host.harness, b"gi", "resize menu query")?;
    host.harness
        .wait_text("⌘ git ", PTY_TIMEOUT)
        .context("wait for menu before resize")?;
    host.harness.resize(24, 80).context("resize PTY to 24x80")?;
    wait_until_for(
        &mut host.harness,
        "menu after 24x80 resize",
        Duration::from_secs(5),
        |contents| has_current_menu(contents, "⌘ git ", 79),
    )?;
    // The column outside the 79-cell overlay can legitimately retain shell
    // text. Check the border itself and independently verify the native screen.
    let actual = wait_native_screen(&mut host, "resize-24-80.json", (24, 80), |contents| {
        has_current_menu(contents, "⌘ git ", 79)
    })?;
    assert_no_old_menu_above_prompt(&actual)?;
    let narrow_contents = host.harness.contents();
    ensure!(
        narrow_contents.lines().count() <= 24,
        "narrow resize produced too many screen rows; screen:\n{narrow_contents}"
    );
    // A ConPTY resize is asynchronous. A changed query acknowledges the
    // narrow child viewport before issuing the next resize, so an old frame
    // reflowed by the outer PTY cannot masquerade as that acknowledgement.
    host.harness.send_text("t")?;
    let query_deadline = Instant::now() + PTY_TIMEOUT;
    loop {
        let buffer = host.harness.event(
            "buffer",
            query_deadline.saturating_duration_since(Instant::now()),
        )?;
        if buffer["line"] == "git" && buffer["cursor"] == 3 {
            break;
        }
        ensure!(
            Instant::now() < query_deadline,
            "native buffer did not acknowledge git after resize"
        );
    }
    wait_until(
        &mut host.harness,
        "editable menu in narrow viewport",
        |contents| {
            current_editor_region(contents).is_some_and(|current| {
                has_border_width(current, 79)
                    && current.contains("⌘ git ")
                    && !current.contains("≈ gi ")
            })
        },
    )?;
    host.harness
        .resize(30, 120)
        .context("resize PTY back to 30x120")?;
    // vt100::set_size crops rather than performing ConPTY's native reflow.
    // Require the actual prompt and menu, without relaxing prompt presence
    // just because that approximate observer lost it during resize.
    let wide = wait_native_screen(&mut host, "resize-30-120.json", (30, 120), |contents| {
        current_editor_region(contents).is_some_and(|current| {
            current.contains("⌘ git ")
                && current.lines().any(|line| {
                    line.find('╭')
                        .zip(line.rfind('╮'))
                        .is_some_and(|(start, end)| {
                            start <= end && line[start..end + '╮'.len_utf8()].chars().count() == 100
                        })
                })
        })
    })?;
    assert_no_old_menu_above_prompt(&wide)?;
    host.harness.send_text("\x1b")?;
    let dismissed =
        wait_native_screen(&mut host, "resize-dismissed.json", (30, 120), |contents| {
            current_editor_region(contents).is_some_and(|current| !current.contains("⌘ git "))
        })?;
    assert_no_old_menu_above_prompt(&dismissed)?;

    host.harness.stop().context("stop host process")?;
    Ok(())
}

#[test]
fn host_finds_real_cargo_and_merges_more_than_512_shell_commands() -> Result<()> {
    let cwd = tempdir()?;
    let mut host = start_host(cwd.path())?;
    if std::env::var("BLUEBERRY_TEST_HOST_WATCHDOG").as_deref() == Ok("1") {
        let source = host._data_dir.path().join("readline_watchdog.cs");
        std::fs::write(&source, include_bytes!("readline_watchdog.cs"))?;
        let log = host._data_dir.path().join("readline-watchdog.log");
        let command = format!(
            "Add-Type -Path '{}'; [Blueberry.Test.ReadlineWatchdog]::Start([Microsoft.PowerShell.PSConsoleReadLine], '{}'); Write-Output WATCHDOG_READY\r",
            source.display().to_string().replace('\'', "''"),
            log.display().to_string().replace('\'', "''"),
        );
        run_and_wait_for_output(
            &mut host.harness,
            command.as_bytes(),
            "WATCHDOG_READY",
            "read-only watchdog",
        )?;
    }
    let cargo_version = std::process::Command::new("cargo")
        .arg("--version")
        .output()
        .context("read the installed Cargo version")?;
    ensure!(cargo_version.status.success(), "Cargo fixture is available");
    let cargo_version = String::from_utf8(cargo_version.stdout)?.trim().to_owned();
    host.harness.send_text("car")?;
    wait_for_editor_line(&mut host.harness, "car")?;
    host.harness.wait_text("⌘ cargo ", PTY_TIMEOUT)?;
    host.harness.send_text("\t --version\r")?;
    wait_for_line(
        &mut host.harness,
        &cargo_version,
        "execution of accepted Cargo command",
    )?;
    wait_until(&mut host.harness, "empty prompt after Cargo", |contents| {
        contents.lines().last().is_some_and(|line| {
            line.trim_start().starts_with("PS ") && line.trim_end().ends_with('>')
        })
    })?;

    run_and_wait_for_output(&mut host.harness,
        b"1..700 | ForEach-Object { Set-Alias ('ssfixture{0:D4}' -f $_) Write-Output }; Write-Output SNAPSHOT_CREATED\r",
        "SNAPSHOT_CREATED", "create session aliases")?;
    // CSI-u keeps Ctrl+Alt+C intact across older ConPTY versions.
    // Win32 CSI_ injection can arrive as plain Ctrl+C on Server 2022.
    host.harness.send(b"\x1b[99;7u")?;
    host.harness.send_text("ssfixture070")?;
    host.harness.wait_text("≈ ssfixture0700", PTY_TIMEOUT)?;
    host.harness.send_text("\t SNAPSHOT_ALIAS_OK\r")?;
    wait_for_line(
        &mut host.harness,
        "SNAPSHOT_ALIAS_OK",
        "alias from final snapshot batch",
    )?;
    wait_until(&mut host.harness, "empty prompt after alias", |contents| {
        contents.lines().last().is_some_and(|line| {
            line.trim_start().starts_with("PS ") && line.trim_end().ends_with('>')
        })
    })?;
    run_and_wait_for_output(&mut host.harness,
        b"Remove-Item Alias:ssfixture0700; Set-Alias ssfixture070x Write-Output; Write-Output SNAPSHOT_CHANGED\r",
        "SNAPSHOT_CHANGED", "replace one session alias")?;
    host.harness.send(b"\x1b[99;7ussfixture070")?;
    wait_until(
        &mut host.harness,
        "removed alias absent from completed snapshot",
        |contents| contents.contains("≈ ssfixture070x") && !contents.contains("≈ ssfixture0700"),
    )?;
    host.harness.finish(Duration::from_secs(5))?;
    Ok(())
}

#[test]
fn host_preserves_psreadline_history_search() -> Result<()> {
    let cwd = tempdir()?;
    let mut host = start_host(cwd.path())?;
    run_and_wait_for_output(
        &mut host.harness,
        b"Write-Output HISTORY_SEARCH_ONE\r",
        "HISTORY_SEARCH_ONE",
        "history fixture one",
    )?;
    run_and_wait_for_output(
        &mut host.harness,
        b"Write-Output HISTORY_SEARCH_TWO\r",
        "HISTORY_SEARCH_TWO",
        "history fixture two",
    )?;
    host.harness.send(b"\x12HISTORY_SEARCH_ONE")?;
    wait_until(
        &mut host.harness,
        "PSReadLine reverse history search",
        |contents| contents.contains("bck-i-search") && contents.contains("HISTORY_SEARCH_ONE"),
    )?;
    let previous_prompt_count = prompt_count(&host.harness.contents());
    host.harness.send_text("\x1b")?;
    wait_until(
        &mut host.harness,
        "history search ends with selected buffer",
        |contents| {
            !contents.contains("bck-i-search")
                && contents
                    .lines()
                    .last()
                    .is_some_and(|line| line.trim_end().ends_with("HISTORY_SEARCH_ONE"))
        },
    )?;
    host.harness.send_text("\r")?;
    wait_for_next_prompt(
        &mut host.harness,
        previous_prompt_count,
        "prompt after selected history command",
    )?;
    ensure!(
        host.harness
            .contents()
            .lines()
            .filter(|line| line.trim() == "HISTORY_SEARCH_ONE")
            .count()
            == 2,
        "history selected the requested command"
    );
    ensure!(
        !host.harness.contents().contains("[24~"),
        "private query keys leaked into history search"
    );
    host.harness.finish(Duration::from_secs(5))?;
    Ok(())
}
