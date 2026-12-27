//! Paired startup measurements of the actual product, not just its adapter.
//! The observation is a VT model fed by a timestamped ConPTY reader. It is
//! explicitly not the time at which physical display pixels change.
use crate::{beta_metrics, metrics, probe::Harness};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheState {
    #[default]
    Ambient,
    Cold,
    Warm,
}

#[derive(Default)]
pub struct EntryOptions<'a> {
    pub profile_entry: bool,
    pub profile_fixture: Option<&'a Path>,
    pub cache_state: CacheState,
}

struct SampleEntry<'a> {
    profile_entry: bool,
    local_appdata: Option<&'a Path>,
    managed_editor_root: Option<&'a str>,
}

fn shell_metadata(screen: &str) -> Option<Value> {
    screen.lines().map(str::trim).find_map(|line| {
        let fields = line.split(':').collect::<Vec<_>>();
        if fields.len() != 4
            || fields[0] != "BB_PRODUCT_META"
            || fields[3] != "BB_PRODUCT_META_END"
            || !fields[1..3].iter().all(|version| {
                version.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    && version
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'-' | b'+'))
            })
        {
            return None;
        }
        Some(json!({"shell_version":fields[1],"psreadline_version":fields[2]}))
    })
}

pub(crate) fn environment(shell: &Path) -> Result<Value> {
    let output=Command::new(shell).args(["-NoProfile","-NonInteractive","-Command",
        "[Console]::WriteLine((@($PROFILE.AllUsersAllHosts,$PROFILE.AllUsersCurrentHost,$PROFILE.CurrentUserAllHosts,$PROFILE.CurrentUserCurrentHost) | ConvertTo-Json -Compress))"])
        .output().context("resolve actual ConsoleHost profile paths")?;
    ensure!(output.status.success(), "profile inventory failed");
    let paths: Vec<String> = serde_json::from_slice(&output.stdout)?;
    let mut hash = Sha256::new();
    let mut inventory = Vec::new();
    for path in paths {
        hash.update((path.len() as u64).to_le_bytes());
        hash.update(path.as_bytes());
        match std::fs::read(&path) {
            Ok(bytes) => {
                hash.update([1]);
                hash.update((bytes.len() as u64).to_le_bytes());
                hash.update(&bytes);
                inventory
                    .push(json!({"path":path,"sha256":format!("{:X}",Sha256::digest(&bytes))}));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                hash.update([0]);
                inventory.push(json!({"path":path,"sha256":null}));
            }
            Err(error) => return Err(error).with_context(|| format!("read profile {path}")),
        }
    }
    let power = Command::new("powercfg.exe")
        .arg("/GETACTIVESCHEME")
        .output()
        .context("read power policy")?;
    ensure!(power.status.success(), "power policy query failed");
    let mut path_identity = Sha256::new();
    for name in ["PATH", "PATHEXT"] {
        let value = std::env::var_os(name);
        path_identity.update([u8::from(value.is_some())]);
        if let Some(value) = value {
            let bytes = value.as_encoded_bytes();
            path_identity.update((bytes.len() as u64).to_le_bytes());
            path_identity.update(bytes);
        }
    }
    // powercfg uses the console code page. Preserve the bytes as a digest as
    // well as a readable label; code-page replacement cannot hide a change.
    Ok(
        json!({"machine_id":std::env::var("COMPUTERNAME").context("missing machine ID")?,
        "power_policy":format!("{:X}",Sha256::digest(&power.stdout)),
        "power_policy_label":String::from_utf8_lossy(&power.stdout).trim(),
        "parent_path_pathext_sha256":format!("{:X}",path_identity.finalize()),
        "profile_sha256":format!("{:X}",hash.finalize()),"profile_inventory":inventory,
        "terminal_rows":30,"terminal_columns":120}),
    )
}

fn stats(values: &[f64]) -> Value {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    json!({"samples":values,"median":(sorted[(sorted.len()-1)/2]+sorted[sorted.len()/2])/2.0,
        "p95":sorted[(sorted.len()*95).div_ceil(100)-1],"unit":"ms"})
}
fn elapsed(harness: &Harness, start: Instant) -> Result<f64> {
    let arrival = harness
        .last_output_arrival()
        .context("observer has no output arrival timestamp")?;
    ensure!(arrival >= start, "stale observer bytes precede sample");
    Ok(arrival.duration_since(start).as_secs_f64() * 1000.0)
}
fn wait(harness: &mut Harness, description: &str, predicate: impl Fn(&str) -> bool) -> Result<()> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let screen = harness.observed_viewport()?;
        if predicate(&screen) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("{description}: {screen}");
        }
        let _ = harness.pump(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(25)),
        );
    }
}
fn adapter(directory: &Path, mut service: impl FnMut(Duration)) -> Result<Value> {
    // StatusWriter publishes asynchronously. The visible menu timestamps have
    // already been captured; wait for its atomic rename outside timed stages.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        for entry in std::fs::read_dir(directory)? {
            let path = entry?.path();
            if !path.is_dir() {
                continue;
            }
            match std::fs::read(path.join("adapter.json")) {
                Ok(bytes) => return Ok(serde_json::from_slice(&bytes)?),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        ensure!(
            Instant::now() < deadline,
            "actual product did not publish adapter status in {}",
            directory.display()
        );
        // Continue answering cursor queries while the status writer catches
        // up. A late ConPTY reply can otherwise become literal editor input.
        service(Duration::from_millis(10));
    }
}
fn live_adapter(harness: &mut Harness, directory: &Path) -> Result<Value> {
    adapter(directory, |timeout| {
        let _ = harness.pump(timeout);
    })
}

// After the last timestamp ConPTY can still be repainting the menu. A
// synchronous process inventory can starve its cursor queries long enough
// for the response to reach PSReadLine as keystrokes during teardown.
fn post_timing_snapshot(
    pid: Option<u32>,
    snapshot: impl FnOnce(u32) -> Option<Value> + Send,
    mut service: impl FnMut(Duration),
) -> Result<Value> {
    let Some(pid) = pid else {
        return Ok(Value::Null);
    };
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| snapshot(pid));
        while !worker.is_finished() {
            service(Duration::from_millis(5));
        }
        Ok(worker
            .join()
            .map_err(|_| anyhow::anyhow!("process snapshot worker panicked"))?
            .unwrap_or(Value::Null))
    })
}

fn finish_measurement(harness: &mut Harness, status: &mut Value) -> Result<()> {
    status["process_tree_after_timing"] = post_timing_snapshot(
        harness.process_id(),
        crate::process_metrics::snapshot_tree,
        |timeout| {
            let _ = harness.pump(timeout);
        },
    )?;
    harness.finish(TIMEOUT)
}

fn metadata_ready(metadata: &Value) -> Result<bool> {
    // Older hosts may report a launch error without setting 'complete'.
    ensure!(
        metadata["error"].is_null(),
        "system metadata failed: {metadata}"
    );
    Ok(metadata["complete"] == true)
}

struct Sample {
    first_prompt: f64,
    first_input: f64,
    first_key: f64,
    first_static: Option<f64>,
    first_dynamic: Option<f64>,
    first_visible_static: Option<f64>,
    first_visible_dynamic: Option<f64>,
    status: Value,
    observations: Option<StartupPoints>,
}

#[derive(Default, serde::Serialize)]
struct StartupPoints {
    launch: Option<i64>,
    #[serde(flatten)]
    spawn: crate::pty::SpawnPoints,
    prompt: Option<i64>,
    key_sent: Option<i64>,
    echo: Option<i64>,
    visible_static: Option<i64>,
    complete_static: Option<i64>,
}

fn first_key_echo(screen: &str, prompt: &str) -> bool {
    if prompt.is_empty() {
        return false;
    }
    let lines: Vec<_> = screen.lines().collect();
    lines.iter().enumerate().any(|(index, line)| {
        let Some(tail) = line.trim_end().strip_prefix(prompt) else {
            return false;
        };
        tail.trim() == "g"
            || (tail.trim().is_empty()
                && lines.get(index + 1).is_some_and(|next| next.trim() == "g"))
    })
}

fn measure(
    executable: &Path,
    shell: &Path,
    directory: &Path,
    candidate: bool,
    host_mode: &str,
    trace_path: Option<&Path>,
    entry: &SampleEntry<'_>,
) -> Result<Sample> {
    let mut env = BTreeMap::from([
        ("BLUEBERRY_NO_HISTORY".into(), "1".into()),
        // Suppress a profile's Blueberry autostart in both paired shells.
        // Otherwise "plain" could silently contain another nested host.
        ("BLUEBERRY_ACTIVE".into(), "1".into()),
        // An ambient profile trace must never turn a formal pair into a traced run.
        ("BLUEBERRY_PROFILE_TRACE".into(), String::new()),
        ("BLUEBERRY_PROFILE_HOOK_QPC".into(), String::new()),
        ("TERM".into(), "xterm-256color".into()),
    ]);
    crate::probe::inherit_native_observer_environment(&mut env);
    if let Some(path) = entry.local_appdata {
        env.insert("LOCALAPPDATA".into(), path.to_string_lossy().into_owned());
    }
    if entry.profile_entry && candidate {
        if let Some(root) = entry.managed_editor_root {
            let mut paths = vec![std::path::PathBuf::from(root)];
            paths.extend(crate::pty::module_search_paths(shell));
            env.insert(
                "PSModulePath".into(),
                std::env::join_paths(paths)?.to_string_lossy().into_owned(),
            );
        }
        env.insert("BLUEBERRY_ACTIVE".into(), String::new());
        env.insert(
            "BLUEBERRY_PROFILE_PROBE_DATA".into(),
            directory.join("data").to_string_lossy().into_owned(),
        );
    }
    env.insert(
        "APPDATA".into(),
        directory
            .join("isolated-appdata")
            .to_string_lossy()
            .into_owned(),
    );
    // Profiles are resolved by PowerShell, independently of the data/history
    // directory. Both modes receive the exact same environment overrides.
    let mut args = if candidate {
        vec![
            "run".into(),
            "--host-mode".into(),
            host_mode.into(),
            "--transport".into(),
            "pipe".into(),
            "--shell".into(),
            shell.to_string_lossy().into_owned(),
            "--data-dir".into(),
            directory.join("data").to_string_lossy().into_owned(),
        ]
    } else {
        let import = std::env::var("BLUEBERRY_TEST_PSREADLINE_MODULE")
            .ok()
            .map(|path| {
                format!(
                    "Import-Module '{}' -ErrorAction Stop; ",
                    path.replace('\'', "''")
                )
            })
            .unwrap_or_default();
        vec![
            "-NoLogo".into(),
            "-NoExit".into(),
            "-Command".into(),
            format!(
                "{import}Import-Module PSReadLine; Set-PSReadLineOption -HistorySaveStyle SaveNothing"
            ),
        ]
    };
    if let Some(path) = trace_path {
        env.insert("BLUEBERRY_PROBE_QPC".into(), "1".into());
        if candidate {
            if entry.profile_entry {
                env.insert(
                    "BLUEBERRY_PROFILE_TRACE".into(),
                    path.to_string_lossy().into_owned(),
                );
            } else {
                args.extend(["--trace".into(), path.to_string_lossy().into_owned()]);
            }
        }
    }
    if candidate && entry.profile_entry {
        args = vec!["-NoLogo".into()];
    }
    let start = Instant::now();
    let mut harness = Harness::start(
        if candidate && !entry.profile_entry {
            executable
        } else {
            shell
        },
        &args,
        directory,
        &env,
        String::new(),
    )?;
    let start = harness.observation_start(start);
    beta_metrics::wait_for_prompt(&mut harness, TIMEOUT)?;
    let mut observations = trace_path.map(|_| StartupPoints {
        launch: harness.spawn_qpc,
        spawn: harness.spawn_points,
        prompt: harness.last_output_qpc(),
        ..Default::default()
    });
    let first_prompt = elapsed(&harness, start)?;
    let before = harness.observed_viewport()?;
    let prompt = before.lines().last().unwrap_or("").trim_end().to_owned();
    let key_start = Instant::now();
    if let Some(points) = &mut observations {
        points.key_sent = Some(crate::latency_layers::qpc()?);
    }
    harness.send_text("g")?;
    wait(&mut harness, "first PSReadLine-confirmed echo", |screen| {
        first_key_echo(screen, &prompt)
    })?;
    let first_input = elapsed(&harness, start)?;
    if let Some(points) = &mut observations {
        points.echo = harness.last_output_qpc();
    }
    let first_key = elapsed(&harness, key_start)?;
    let mut first_visible_static = None;
    let mut first_visible_dynamic = None;
    let (first_static, first_dynamic, mut status) = if candidate {
        wait(&mut harness, "first visible static candidate", |screen| {
            screen.lines().any(|line| line.contains("› "))
        })?;
        first_visible_static = Some(elapsed(&harness, key_start)?);
        if let Some(points) = &mut observations {
            points.visible_static = harness.last_output_qpc();
        }
        wait(&mut harness, "first complete static menu", |screen| {
            beta_metrics::has_complete_status(screen)
                && screen.lines().any(|line| line.contains("› "))
        })?;
        let first_static = elapsed(&harness, key_start)?;
        if let Some(points) = &mut observations {
            points.complete_static = harness.last_output_qpc();
        }
        let mut status = live_adapter(&mut harness, &directory.join("data"))?;
        ensure!(
            status["transport"] == "pipe",
            "actual product transport degraded"
        );
        if host_mode == "direct" {
            ensure!(
                status["host_mode"] == "direct" && status["automatic_menu"] == true,
                "direct automatic menu unavailable: {status}"
            );
        }
        #[cfg(windows)]
        if host_mode == "nested" {
            let expected = crate::conpty::build_identity();
            ensure!(
                status["conpty"]["mode"] == "pinned"
                    && status["conpty"]["sha256"] == expected["sha256"]
                    && status["conpty"]["files"] == expected["files"],
                "Nested product ConPTY identity mismatch: {}",
                status["conpty"]
            );
        }
        harness.send(b"\x01\x7f")?;
        wait(&mut harness, "clear first query", |screen| {
            !screen.contains("› ")
        })?;
        let dynamic_start = Instant::now();
        harness.send_text("cd bb-product-probe-dir")?;
        wait(&mut harness, "first visible dynamic candidate", |screen| {
            screen
                .lines()
                .any(|line| line.contains("bb-product-probe-dir") && line.contains("› "))
        })?;
        first_visible_dynamic = Some(elapsed(&harness, dynamic_start)?);
        wait(&mut harness, "first complete dynamic menu", |screen| {
            beta_metrics::has_complete_status(screen)
                && screen
                    .lines()
                    .any(|line| line.contains("bb-product-probe-dir") && line.contains("› "))
        })?;
        let first_dynamic = elapsed(&harness, dynamic_start)?;
        if entry.local_appdata.is_some() {
            // Cache preparation/status collection is outside all timed stages.
            // Do not silently call an unavailable or still-pending cache warm.
            let deadline = Instant::now() + TIMEOUT;
            loop {
                status = live_adapter(&mut harness, &directory.join("data"))?;
                let metadata = &status["system_commands"];
                if metadata_ready(metadata)? {
                    break;
                }
                ensure!(
                    Instant::now() < deadline,
                    "system metadata did not finish: {metadata}"
                );
                let _ = harness.pump(Duration::from_millis(5));
            }
        }
        finish_measurement(&mut harness, &mut status)?;
        (Some(first_static), Some(first_dynamic), status)
    } else {
        harness.send(b"\x01\x7f")?;
        harness.send_text("Write-Output ('BB_PRODUCT_META:' + $PSVersionTable.PSVersion.ToString() + ':' + (Get-Command Get-PSReadLineOption -CommandType Cmdlet -ErrorAction Stop).Module.Version.ToString() + ':BB_PRODUCT_META_END')\r")?;
        wait(&mut harness, "plain version metadata", |screen| {
            shell_metadata(screen).is_some()
        })?;
        let contents = harness.observed_viewport()?;
        let mut status = shell_metadata(&contents).context("missing complete plain metadata")?;
        // Collect the actually loaded assembly after all timed observations.
        // Windows inbox modules can share a version label with a different
        // upstream binary, so the label alone is not a reproducible baseline.
        let metadata_path = directory.join("plain-editor.txt");
        let command = format!(
            "[IO.File]::WriteAllLines('{}', [string[]]@((Get-Command Get-PSReadLineOption -CommandType Cmdlet -ErrorAction Stop).Module.Path,[Microsoft.PowerShell.PSConsoleReadLine].Assembly.Location,[Microsoft.PowerShell.PSConsoleReadLine].Assembly.FullName,[BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash([IO.File]::ReadAllBytes([Microsoft.PowerShell.PSConsoleReadLine].Assembly.Location))).Replace('-',''))); Write-Output 'BB_PLAIN_IDENTITY_DONE'\r",
            metadata_path.to_string_lossy().replace('\'', "''")
        );
        harness.send_text(&command)?;
        wait(&mut harness, "plain assembly identity", |screen| {
            screen
                .lines()
                .any(|line| line.trim() == "BB_PLAIN_IDENTITY_DONE")
        })?;
        let metadata = std::fs::read_to_string(&metadata_path).with_context(|| {
            format!(
                "read plain identity {}: {}",
                metadata_path.display(),
                harness.viewport_contents()
            )
        })?;
        let fields = metadata.lines().collect::<Vec<_>>();
        ensure!(
            fields.len() == 4
                && fields[3].len() == 64
                && fields[3].bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid plain DLL identity"
        );
        status["editor"] = json!({"module_path":fields[0],"dll_path":fields[1],"assembly":fields[2],"dll_sha256":fields[3]});
        finish_measurement(&mut harness, &mut status)?;
        (None, None, status)
    };
    status["native_observer"] = json!(harness.native_observer_identity());
    status["virtual_da1_reply"] = json!(harness.answered_opening());
    Ok(Sample {
        first_prompt,
        first_input,
        first_key,
        first_static,
        first_dynamic,
        first_visible_static,
        first_visible_dynamic,
        status,
        observations,
    })
}

pub fn run(executable: &Path, shell: &Path, iterations: u16, host_mode: &str) -> Result<Value> {
    run_with_trace(executable, shell, iterations, host_mode, None)
}
pub fn run_with_trace(
    executable: &Path,
    shell: &Path,
    iterations: u16,
    host_mode: &str,
    trace_directory: Option<&Path>,
) -> Result<Value> {
    run_with_entry(
        executable,
        shell,
        iterations,
        host_mode,
        trace_directory,
        false,
        None,
    )
}

pub fn run_with_entry(
    executable: &Path,
    shell: &Path,
    iterations: u16,
    host_mode: &str,
    trace_directory: Option<&Path>,
    profile_entry: bool,
    profile_fixture: Option<&Path>,
) -> Result<Value> {
    run_with_options(
        executable,
        shell,
        iterations,
        host_mode,
        trace_directory,
        EntryOptions {
            profile_entry,
            profile_fixture,
            cache_state: CacheState::Ambient,
        },
    )
}

pub fn run_with_options(
    executable: &Path,
    shell: &Path,
    iterations: u16,
    host_mode: &str,
    trace_directory: Option<&Path>,
    options: EntryOptions<'_>,
) -> Result<Value> {
    let EntryOptions {
        profile_entry,
        profile_fixture,
        cache_state,
    } = options;
    ensure!(
        iterations > 0 && matches!(host_mode, "direct" | "nested"),
        "invalid product probe options"
    );
    ensure!(
        cache_state == CacheState::Ambient || host_mode == "direct",
        "isolated metadata cache measurements require Direct"
    );
    let entry_fixture = if profile_entry {
        ensure!(host_mode == "direct", "profile entry requires Direct");
        let home = shell.parent().context("profile entry shell directory")?;
        let default_fixture = home.join("blueberry-profile-probe.json");
        let fixture_path = profile_fixture.unwrap_or(&default_fixture);
        let fixture: Value = serde_json::from_slice(&std::fs::read(fixture_path)?)?;
        let profile_path = Path::new(
            fixture["profile"]
                .as_str()
                .context("profile entry fixture must identify its profile")?,
        );
        ensure!(profile_path.is_absolute(), "profile path must be absolute");
        ensure!(
            fixture["executable_sha256"] == metrics::executable_sha256(executable)?,
            "profile entry executable changed"
        );
        ensure!(
            fixture["shell_sha256"] == metrics::executable_sha256(shell)?,
            "profile entry shell changed"
        );
        ensure!(
            fixture["profile_sha256"] == metrics::executable_sha256(profile_path)?,
            "profile entry profile changed"
        );
        if trace_directory.is_some() {
            ensure!(
                std::fs::read_to_string(profile_path)?.contains("BLUEBERRY_PROFILE_TRACE"),
                "regenerate the isolated profile fixture to enable diagnostic tracing"
            );
        }
        Some(fixture)
    } else {
        None
    };
    let managed_editor_root = entry_fixture
        .as_ref()
        .and_then(|f| f["managed_editor_root"].as_str());
    let frozen = environment(shell)?;
    // Probe setup is outside both members of every pair and reported separately.
    // Nested product setup remains inside the measured child process lifetime.
    let runtime_start = Instant::now();
    crate::conpty::ensure_loaded()?;
    let probe_runtime_prepare_ms = runtime_start.elapsed().as_secs_f64() * 1000.0;
    let trace_path = trace_directory
        .map(|path| {
            std::fs::create_dir_all(path)?;
            std::fs::canonicalize(path)
        })
        .transpose()?;
    let trace_directory = trace_path.as_deref();
    let identity = metrics::build_identity(executable)?;
    ensure!(
        trace_directory.is_some()
            || (!cfg!(feature = "allocation-diagnostics")
                && identity["allocation_diagnostics"] != true),
        "allocation diagnostics require a separate traced batch, not formal timing"
    );
    let executable_hash = metrics::executable_sha256(executable)?;
    let root =
        std::env::temp_dir().join(format!("blueberry-product-probe-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let warm_local = root.join("warm-localappdata");
    let preparation = if cache_state == CacheState::Warm {
        let directory = root.join("preparation");
        std::fs::create_dir_all(directory.join("bb-product-probe-dir"))?;
        let started = Instant::now();
        let prepared = measure(
            executable,
            shell,
            &directory,
            true,
            host_mode,
            None,
            &SampleEntry {
                managed_editor_root,
                profile_entry,
                local_appdata: Some(&warm_local),
            },
        )?;
        ensure!(
            prepared.status["system_commands"]["cache"] == "rebuild",
            "fresh isolated cache was not built: {}",
            prepared.status["system_commands"]
        );
        Some(json!({
            "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
            "included_in_timed_pairs": false,
            "system_commands": prepared.status["system_commands"],
        }))
    } else {
        None
    };
    let mut plain = Vec::new();
    let mut candidate = Vec::new();
    let mut delta = Vec::new();
    let mut keys = Vec::new();
    let mut plain_prompts = Vec::new();
    let mut candidate_prompts = Vec::new();
    let mut static_menus = Vec::new();
    let mut dynamic_menus = Vec::new();
    let mut visible_static_menus = Vec::new();
    let mut visible_dynamic_menus = Vec::new();
    let mut shells = Vec::new();
    let mut psreadline = Vec::new();
    let mut transports = Vec::new();
    let mut hosts = Vec::new();
    let mut automatic_menus = Vec::new();
    let mut editors = Vec::new();
    let mut plain_editors = Vec::new();
    let mut observers = Vec::new();
    let mut virtual_da1_reply = None;
    let mut process_trees = Vec::new();
    let mut orders = Vec::new();
    let mut cache_observations = Vec::new();
    let mut startup_observations = Vec::new();
    for index in 0..iterations {
        let directory = root.join(format!("pair-{index}"));
        std::fs::create_dir_all(directory.join("bb-product-probe-dir"))?;
        let cold_local = directory.join("cold-localappdata");
        let entry = SampleEntry {
            managed_editor_root,
            profile_entry,
            local_appdata: match cache_state {
                CacheState::Ambient => None,
                CacheState::Cold => Some(&cold_local),
                CacheState::Warm => Some(&warm_local),
            },
        };
        let order = if index % 2 == 0 {
            [false, true]
        } else {
            [true, false]
        };
        orders.push(order.map(|candidate| if candidate { "candidate" } else { "plain" }));
        let mut baseline = None;
        let mut product = None;
        for mode in order {
            let trace_path =
                trace_directory.map(|root| root.join(format!("direct-product-{index}.jsonl")));
            let result = measure(
                executable,
                shell,
                &directory,
                mode,
                host_mode,
                trace_path.as_deref(),
                &entry,
            )
            .with_context(|| {
                format!("pair {index}, {}", if mode { "candidate" } else { "plain" })
            })?;
            if mode {
                product = Some(result);
            } else {
                baseline = Some(result);
            }
        }
        let baseline = baseline.unwrap();
        let product = product.unwrap();
        if let Some(directory) = trace_directory {
            ensure!(
                directory
                    .join(format!("direct-product-{index}.jsonl"))
                    .is_file(),
                "host did not produce a diagnostic trace"
            );
            startup_observations.push(json!({"pair":index,"plain":baseline.observations,"candidate":product.observations}));
        }
        if cache_state != CacheState::Ambient {
            let expected = if cache_state == CacheState::Warm {
                "hit"
            } else {
                "rebuild"
            };
            ensure!(
                product.status["system_commands"]["cache"] == expected,
                "unexpected cache state in pair {index}: {}",
                product.status["system_commands"]
            );
        }
        cache_observations.push(product.status["system_commands"].clone());
        ensure!(
            baseline.status["native_observer"] == product.status["native_observer"],
            "paired observer identities differ"
        );
        observers.push(product.status["native_observer"].clone());
        let reply = product.status["virtual_da1_reply"]
            .as_bool()
            .context("missing virtual terminal status")?;
        ensure!(
            baseline.status["virtual_da1_reply"] == reply
                && *virtual_da1_reply.get_or_insert(reply) == reply,
            "virtual terminal handshake changed in pair {index}"
        );
        process_trees.push(json!({"plain":baseline.status["process_tree_after_timing"], "candidate":product.status["process_tree_after_timing"]}));
        if let Some(first) = plain_editors.first() {
            ensure!(
                first == &baseline.status["editor"],
                "plain editor identity changed during batch"
            );
        }
        plain_editors.push(baseline.status["editor"].clone());
        ensure!(
            baseline.status["shell_version"] == product.status["shell_version"],
            "paired Shell versions differ: plain={}, candidate={}",
            baseline.status["shell_version"],
            product.status["shell_version"]
        );
        ensure!(
            product.status["psreadline_version"]
                .as_str()
                .is_some_and(|version| version.trim_end_matches(".0")
                    == baseline.status["psreadline_version"]
                        .as_str()
                        .unwrap_or("")
                        .trim_end_matches(".0")),
            "paired PSReadLine versions differ"
        );
        delta.push(product.first_input - baseline.first_input);
        plain_prompts.push(baseline.first_prompt);
        candidate_prompts.push(product.first_prompt);
        plain.push(baseline.first_input);
        candidate.push(product.first_input);
        keys.push(product.first_key);
        static_menus.push(product.first_static.unwrap());
        dynamic_menus.push(product.first_dynamic.unwrap());
        visible_static_menus.push(product.first_visible_static.unwrap());
        visible_dynamic_menus.push(product.first_visible_dynamic.unwrap());
        shells.push(product.status["shell_version"].clone());
        psreadline.push(product.status["psreadline_version"].clone());
        transports.push(product.status["transport"].clone());
        hosts.push(product.status["host_mode"].clone());
        automatic_menus.push(product.status["automatic_menu"].clone());
        editors.push(json!({"mode":product.status["editor_mode"],"patch":product.status["editor_patch"],
            "dll_sha256":product.status["editor_dll_sha256"],"fallback_reason":product.status["editor_fallback_reason"]}));
    }
    ensure!(
        environment(shell)? == frozen,
        "environment changed: whole batch invalidated; retain scratch at {}",
        root.display()
    );
    ensure!(
        metrics::executable_sha256(executable)? == executable_hash,
        "measured EXE changed during batch"
    );
    let mut report = json!({"schema":3,"measurement":"complete_product","adapter_source":"embedded","iterations":iterations,
        "source_commit":identity["commit"],"source_dirty":identity["dirty"],"build":identity["profile"],
        "platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"shell":shell,"host_mode":host_mode,
        "executable_sha256":executable_hash,"profile_mode":"with_profile","no_profile":false,
        "trace":if trace_directory.is_some(){"enabled"}else{"disabled"},"trace_directory":trace_directory,
        "os_cache_cleared":false,"index_cache":"new directory per pair","scratch_directory":root,
        "profile_autostart":"suppressed identically with BLUEBERRY_ACTIVE=1",
        "observation":"VT observation formed from receive-thread timestamps; physical screen pixels are not measured",
        "startup_orders":orders,"plain_first_input":stats(&plain),"candidate_first_input":stats(&candidate),
        "paired_first_input_delta":stats(&delta),"first_key_echo":stats(&keys),"first_static_candidate":stats(&static_menus),
        "first_dynamic_candidate":stats(&dynamic_menus),"shell_versions":shells,"psreadline_versions":psreadline,
        "actual_transports":transports,"actual_host_modes":hosts,"actual_automatic_menu":automatic_menus,
        "editors":editors,"private_editors":identity["private_editors"],
        "product_conpty":identity["conpty"],"probe_conpty":crate::conpty::loaded_identity(),"probe_runtime_prepare_ms":probe_runtime_prepare_ms,
        "editor_eligible":host_mode!="direct" || editors.iter().all(|editor|editor["mode"]=="editor_hooks_v1")});
    report
        .as_object_mut()
        .unwrap()
        .extend(frozen.as_object().unwrap().clone());
    report["plain_editors"] = json!(plain_editors);
    report["plain_first_prompt"] = stats(&plain_prompts);
    report["candidate_first_prompt"] = stats(&candidate_prompts);
    report["prompt_readiness_confirmation"] = json!(
        "The observed prompt is followed by a verified PSReadLine first-key echo in the same sample"
    );
    report["actual_entry"] = json!(if profile_entry {
        "isolated_automatic_profile"
    } else {
        "direct_executable"
    });
    report["entry_fixture"] = json!(entry_fixture);
    report["local_cache_state"] = json!(cache_state);
    report["local_cache_preparation"] = json!(preparation);
    report["system_metadata_observations"] = json!(cache_observations);
    report["local_appdata_isolated"] = json!(cache_state != CacheState::Ambient);
    if profile_entry {
        report["profile_autostart"] = json!(
            "candidate executes the generated managed block during automatic profile loading; plain suppresses it with BLUEBERRY_ACTIVE=1"
        );
    }
    // Retain historical fields (which required a complete menu) for existing
    // evidence readers; expose unambiguous first/complete observations too.
    report["first_visible_static_candidate"] = stats(&visible_static_menus);
    if trace_directory.is_some() {
        report["qpc_frequency_hz"] = json!(crate::latency_layers::qpc_frequency()?);
        report["startup_qpc"] = json!(startup_observations);
    }
    report["first_visible_dynamic_candidate"] = stats(&visible_dynamic_menus);
    report["complete_static_candidates"] = stats(&static_menus);
    report["complete_dynamic_candidates"] = stats(&dynamic_menus);
    report["diagnostic_only"] = json!(cfg!(debug_assertions) || trace_directory.is_some());
    report["probe_build_profile"] = json!(env!("BLUEBERRY_BUILD_PROFILE"));
    report["probe_source_commit"] = json!(env!("BLUEBERRY_BUILD_COMMIT"));
    report["probe_source_dirty"] = json!(env!("BLUEBERRY_BUILD_DIRTY") == "true");
    report["probe_executable_sha256"] =
        json!(metrics::executable_sha256(&std::env::current_exe()?)?);
    report["native_observers"] = json!(observers);
    report["virtual_da1_reply"] = json!(virtual_da1_reply);
    report["process_trees_after_timing"] = json!(process_trees);
    report["process_tree_observation"] = json!(
        "untimed snapshot after candidate measurements; transient startup processes are not captured"
    );
    report["screen_pixels"] = json!("not_measured");
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_inventory_keeps_servicing_terminal_queries() -> Result<()> {
        let (reply, received) = std::sync::mpsc::sync_channel(1);
        let status = post_timing_snapshot(
            Some(123),
            move |pid| {
                received.recv_timeout(Duration::from_secs(2)).ok()?;
                Some(json!({"pid": pid, "complete": true}))
            },
            |timeout| {
                assert!(timeout <= Duration::from_millis(5));
                let _ = reply.try_send(());
                std::thread::yield_now();
            },
        )?;
        assert_eq!(status, json!({"pid": 123, "complete": true}));
        assert_eq!(
            post_timing_snapshot(None, |_| unreachable!(), |_| unreachable!())?,
            Value::Null
        );
        assert_eq!(
            post_timing_snapshot(Some(123), |_| None, |_| {})?,
            Value::Null
        );
        Ok(())
    }

    #[test]
    fn metadata_errors_never_wait_for_a_completion_event() {
        assert!(!metadata_ready(&json!({"complete":false,"error":null})).unwrap());
        assert!(metadata_ready(&json!({"complete":true,"error":null})).unwrap());
        for status in [
            json!({"error":"launch failed"}),
            json!({"complete":false,"error":"launch failed"}),
            json!({"complete":true,"error":"launch failed"}),
        ] {
            let error = metadata_ready(&status).unwrap_err();
            assert!(error.to_string().contains("launch failed"));
        }
    }

    #[test]
    fn reads_status_published_after_the_first_menu() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let session = dir.path().join("session");
        std::fs::create_dir(&session)?;
        let writer = std::thread::spawn(move || -> std::io::Result<()> {
            std::fs::write(session.join("adapter.tmp"), br#"{"automatic_menu":true}"#)?;
            std::thread::sleep(Duration::from_millis(40));
            std::fs::rename(session.join("adapter.tmp"), session.join("adapter.json"))
        });
        let status = adapter(dir.path(), std::thread::sleep)?;
        writer.join().unwrap()?;
        assert_eq!(status["automatic_menu"], true);
        Ok(())
    }
    #[test]
    fn first_echo_can_wrap_but_must_immediately_follow_the_actual_prompt() {
        let prompt = "PS fixture-pair-10>";
        assert!(first_key_echo("PS fixture-pair-10> g", prompt));
        assert!(first_key_echo("PS fixture-pair-10>  \n g  ", prompt));
        for screen in [
            "PS fixture-pair-10>\n\ng",
            "PS other-pair>\ng",
            "PS fixture-pair-10>\ngit",
            "PS fixture-pair-10>\n│› g",
            "PS fixture-pair-10>",
        ] {
            assert!(!first_key_echo(screen, prompt), "{screen}");
        }
        assert!(!first_key_echo("g", ""));
    }
    #[test]
    fn metadata_rejects_echo_fragments_and_incomplete_output() {
        for echo in [
            "BB_PRODUCT_META:5.1",
            "BB_PRODUCT_META:' + $PSVersionTable.PSVersion.ToString() + ':2.4.5:BB_PRODUCT_META_END",
        ] {
            assert!(shell_metadata(echo).is_none());
        }
        let screen = "BB_PRODUCT_META:' + $PSVersionTable.PSVersion.ToString() + ':2.4.5:BB_PRODUCT_META_END\nBB_PRODUCT_META:5.1.26100.9444:2.4.5:BB_PRODUCT_META_END\nPS >";
        assert_eq!(
            shell_metadata(screen).unwrap()["shell_version"],
            "5.1.26100.9444"
        );
    }
}
