//! Opt-in Linux ROS graph snapshots. Only names from the system distribution
//! enter the menu. No shell, user-site Python, launch files or project binaries.
use super::*;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    fs,
    sync::{Mutex, Weak, atomic::AtomicBool, mpsc},
    time::Instant,
};

const TTL: Duration = Duration::from_secs(2);
type Wake = (u64, Weak<Mutex<UnixStream>>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Resource {
    Topic,
    Service,
    Node,
    Action,
}

impl Resource {
    pub fn for_arguments(args: &[String]) -> Option<Self> {
        let [family, verb, rest @ ..] = args else {
            return None;
        };
        if crate::providers::ros2_positional_count(rest)? != 0 {
            return None;
        }
        match (family.as_str(), verb.as_str()) {
            ("topic", "echo" | "info" | "hz" | "bw" | "type" | "delay" | "pub") => {
                Some(Self::Topic)
            }
            ("service", "type" | "call" | "info" | "echo") => Some(Self::Service),
            ("node", "info")
            | ("lifecycle", "get" | "list" | "set")
            | ("param", "get" | "set" | "list" | "describe" | "dump" | "delete" | "load") => {
                Some(Self::Node)
            }
            ("action", "info" | "send_goal") => Some(Self::Action),
            _ => None,
        }
    }
    fn family(self) -> &'static str {
        match self {
            Self::Topic => "topic",
            Self::Service => "service",
            Self::Node => "node",
            Self::Action => "action",
        }
    }
    fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::Topic, true) => "Active ROS 2 topic",
            (Self::Service, true) => "Active ROS 2 service",
            (Self::Node, true) => "Active ROS 2 node",
            (Self::Action, true) => "Active ROS 2 action",
            (Self::Topic, false) => "当前 ROS 2 话题",
            (Self::Service, false) => "当前 ROS 2 服务",
            (Self::Node, false) => "当前 ROS 2 节点",
            (Self::Action, false) => "当前 ROS 2 动作",
        }
    }
}

fn valid_name(s: &str) -> bool {
    s.len() <= 256
        && s.strip_prefix('/').is_some_and(|rest| {
            rest.split('/').all(|part| {
                !part.is_empty()
                    && !part.as_bytes()[0].is_ascii_digit()
                    && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        })
}

fn command(kind: Resource, vars: &BTreeMap<String, String>) -> Option<Command> {
    let distro = vars.get("ROS_DISTRO")?;
    if !matches!(distro.as_str(), "humble" | "jazzy" | "lyrical") {
        return None;
    }
    // Dropping a security policy or a custom DDS transport could silently
    // broaden discovery. Refuse live queries for these environments.
    if [
        "ROS_SECURITY_ENABLE",
        "ROS_SECURITY_STRATEGY",
        "CYCLONEDDS_URI",
        "FASTRTPS_DEFAULT_PROFILES_FILE",
        "FASTDDS_DEFAULT_PROFILES_FILE",
    ]
    .iter()
    .any(|key| vars.get(*key).is_some_and(|s| !s.is_empty()))
    {
        return None;
    }
    let root = Path::new("/opt/ros").join(distro);
    let active = env::split_paths(vars.get("AMENT_PREFIX_PATH")?).any(|p| p == root);
    let exe = Path::new("/usr/bin/python3");
    if !active || !exe.is_file() {
        return None;
    }
    let mut cmd = Command::new(exe);
    cmd.current_dir("/")
        .env_clear()
        .args([
            "-I",
            "-B",
            "-c",
            include_str!("ros_graph.py"),
            kind.family(),
        ])
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("ROS_DISTRO", distro)
        .env("ROS_VERSION", "2")
        .env("ROS_PYTHON_VERSION", "3")
        .env("AMENT_PREFIX_PATH", &root);
    // Keep the current domain and discovery restrictions. Never inherit
    // arbitrary workspace or Conda plugin/library paths in the graph worker.
    for key in [
        "ROS_DOMAIN_ID",
        "ROS_LOCALHOST_ONLY",
        "ROS_AUTOMATIC_DISCOVERY_RANGE",
        "ROS_STATIC_PEERS",
        "ROS_DISCOVERY_SERVER",
        "RMW_IMPLEMENTATION",
    ] {
        if let Some(value) = vars.get(key).filter(|v| !v.is_empty()) {
            cmd.env(key, value);
        }
    }
    for key in ["PYTHONPATH", "LD_LIBRARY_PATH"] {
        let paths = env::split_paths(vars.get(key)?)
            .filter(|p| p.starts_with(&root))
            .filter_map(|p| p.canonicalize().ok())
            .filter(|p| p.starts_with(&root))
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return None;
        }
        cmd.env(key, env::join_paths(paths).ok()?);
    }
    Some(cmd)
}

fn collect(
    kind: Resource,
    vars: &BTreeMap<String, String>,
    stop: &AtomicBool,
) -> Result<Vec<String>, &'static str> {
    let dir = tempfile::tempdir().map_err(|_| "unavailable")?;
    let mut cmd = command(kind, vars).ok_or("not-sourced")?;
    cmd.env("HOME", dir.path()).env("ROS_HOME", dir.path());
    let out = crate::bounded_process::capture_command(cmd, stop).map_err(|e| {
        if stop.load(Ordering::Relaxed) {
            "cancelled"
        } else if e.contains("2 秒") {
            "timeout"
        } else {
            "unavailable"
        }
    })?;
    let data = std::str::from_utf8(&out.stdout).map_err(|_| "invalid")?;
    // Warnings about deprecated middleware settings may appear on stderr
    // even when the probe successfully returns an empty graph.
    let mut names: Vec<_> = data
        .lines()
        .filter(|s| valid_name(s))
        .take(4096)
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

struct SnapshotData {
    resource: Resource,
    at: Instant,
    result: Result<Vec<String>, &'static str>,
}

#[derive(Default)]
struct State {
    // Cache policy only while a watcher is attached to the settings file.
    policy: Option<(bool, bool)>,
    worker: Option<mpsc::SyncSender<()>>,
    running: Option<(Resource, Arc<AtomicBool>)>,
    last: Option<SnapshotData>,
    listener: Option<Wake>,
    environment: Option<Weak<BTreeMap<String, String>>>,
}

impl State {
    fn invalidate(&mut self) {
        if let Some((_, stop)) = self.running.take() {
            stop.store(true, Ordering::Release);
        }
        self.last = None;
        self.environment = None;
    }
}

fn wake(listener: Option<Wake>) {
    if let Some((id, socket)) = listener
        && let Some(socket) = socket.upgrade()
        && let Ok(mut out) = socket.lock()
    {
        let _ = writeln!(out, "{id}\trefresh");
    }
}

pub(super) struct Graph {
    state: Arc<Mutex<State>>,
    config: PathBuf,
    report: PathBuf,
    watcher: Mutex<Option<RecommendedWatcher>>,
}

impl Drop for Graph {
    fn drop(&mut self) {
        self.invalidate();
    }
}

impl Graph {
    pub fn new(config: PathBuf, report: PathBuf) -> Self {
        Self {
            config,
            report,
            state: Default::default(),
            watcher: Default::default(),
        }
    }

    pub fn invalidate(&self) {
        let mut s = self.state.lock().unwrap();
        s.invalidate();
        s.listener = None;
    }

    fn watch_config(&self) -> notify::Result<()> {
        let mut holder = self.watcher.lock().unwrap();
        if holder.is_some() {
            return Ok(());
        }
        let state = Arc::downgrade(&self.state);
        let file = self.config.clone();
        let mut guard =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(event) = event
                    && (event.kind.is_access() || !event.paths.contains(&file))
                {
                    return;
                }
                if let Some(state) = state.upgrade() {
                    let listener = {
                        let mut state = state.lock().unwrap();
                        state.invalidate();
                        state.policy = None;
                        state.listener.take()
                    };
                    wake(listener);
                }
            })?;
        guard.watch(
            self.config.parent().unwrap_or(Path::new(".")),
            RecursiveMode::NonRecursive,
        )?;
        *holder = Some(guard);
        Ok(())
    }

    pub fn has_live(rows: &Completion) -> bool {
        rows.candidates
            .iter()
            .any(|row| row.source.starts_with("ros2.live."))
    }

    pub fn current(&self, client: Option<(u64, &session::Writer)>) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.last.is_none() {
            return false;
        }
        if let Some((id, writer)) = client {
            state.listener = Some((id, Arc::downgrade(writer)));
        }
        true
    }

    // One live stream per shell. Another edit for the same family updates
    // the subscriber, without starting an extra probe or blocking the editor.
    pub fn project(
        &self,
        kind: Resource,
        vars: &Arc<BTreeMap<String, String>>,
        client: Option<(u64, &session::Writer)>,
        rows: &mut Completion,
        english: bool,
        prefix: &str,
    ) {
        if !cfg!(target_os = "linux")
            || !vars.contains_key("ROS_DISTRO")
            || self.watch_config().is_err()
        {
            self.invalidate();
            return;
        }
        let mut s = self.state.lock().unwrap();
        let (enabled, manual_only) = *s.policy.get_or_insert_with(|| {
            config::load(Some(&self.config))
                .map(|c| (c.ros_discovery(), c.resources_for("ros2") == "manual"))
                .unwrap_or_default()
        });
        if !enabled {
            s.invalidate();
            s.listener = None;
            if client.is_none() {
                rows.error = Some(
                    if english {
                        "Live discovery is off. Select ros2 in tools and press F6."
                    } else {
                        "实时发现已关闭。可在工具设置中选择 ros2 并按 F6 开启。"
                    }
                    .into(),
                );
            }
            return;
        }
        if manual_only && client.is_some() {
            return;
        }
        if !s
            .environment
            .as_ref()
            .is_some_and(|old| old.ptr_eq(&Arc::downgrade(vars)))
        {
            s.invalidate();
            s.environment = Some(Arc::downgrade(vars));
        }
        if let Some((id, writer)) = client {
            s.listener = Some((id, Arc::downgrade(writer)));
        }
        if let Some(snapshot) = &s.last
            && snapshot.resource == kind
            && snapshot.at.elapsed() < TTL
        {
            let names = match &snapshot.result {
                Ok(names) => names,
                Err(status) => {
                    rows.error = Some(match (*status, english) {
                        ("timeout",true) => "ROS 2 discovery timed out after 2 seconds.",
                        ("timeout",false) => "ROS 2 实时发现超过 2 秒，已停止查询。",
                        (_,true) => "ROS 2 discovery unavailable. Check the sourced distribution and DDS settings.",
                        (_,false) => "ROS 2 实时发现不可用，请检查已加载的发行版和 DDS 配置。"
                    }.into());
                    return;
                }
            };
            for name in names.iter().filter(|name| name.starts_with(prefix)) {
                rows.candidates.push(Candidate {
                    id: format!("ros2.{}:{name}", kind.family()),
                    label: name.clone(),
                    insert_text: name.clone(),
                    append_space: true,
                    description: kind.label(english).into(),
                    kind: crate::model::CandidateKind::Value,
                    source: format!("ros2.live.{}", kind.family()),
                    ..Default::default()
                });
            }
            return;
        }
        if s.worker.is_none() {
            let (tx, rx) = mpsc::sync_channel(1);
            let state = Arc::downgrade(&self.state);
            let report = self.report.clone();
            if std::thread::Builder::new()
                .name("blueberry-ros".into())
                .spawn(move || run(state, report, rx))
                .is_err()
            {
                return;
            }
            s.worker = Some(tx);
        }
        rows.pending = true;
        if client.is_none() {
            rows.error = Some(
                if english {
                    "Discovering ROS 2 resources…"
                } else {
                    "正在发现当前 ROS 2 域的资源…"
                }
                .into(),
            );
        }
        if s.running.as_ref().is_some_and(|(k, _)| *k == kind) {
            return;
        }
        if let Some((_, old)) = s.running.take() {
            old.store(true, Ordering::Release);
        }
        s.running = Some((kind, Arc::new(AtomicBool::new(false))));
        let _ = s.worker.as_ref().unwrap().try_send(());
    }
}

// A single lazily created worker consumes the most recent request. The
// capacity-one signal cannot grow into a queue of obsolete ROS processes.
fn run(weak: Weak<Mutex<State>>, report: PathBuf, changes: mpsc::Receiver<()>) {
    while changes.recv().is_ok() {
        let Some(state) = weak.upgrade() else { return };
        let (kind, stop, vars) = {
            let mut s = state.lock().unwrap();
            let Some((kind, stop)) = s.running.clone() else {
                continue;
            };
            let Some(vars) = s.environment.as_ref().and_then(Weak::upgrade) else {
                s.invalidate();
                continue;
            };
            (kind, stop, vars)
        };
        let start = Instant::now();
        let result = collect(kind, &vars, &stop);
        let elapsed = start.elapsed().as_millis();
        let (status, listener) = {
            let mut state = state.lock().unwrap();
            if stop.load(Ordering::Acquire)
                || !state
                    .running
                    .as_ref()
                    .is_some_and(|(_, current)| Arc::ptr_eq(current, &stop))
            {
                ("discarded", None)
            } else {
                state.running = None;
                let status = result.as_ref().err().copied().unwrap_or("ready");
                state.last = Some(SnapshotData {
                    resource: kind,
                    at: Instant::now(),
                    result,
                });
                (status, state.listener.clone())
            }
        };
        // Session-local metrics contain no resource names or environment values.
        let _ = fs::write(
            &report,
            serde_json::json!({"resource":kind.family(), "status":status, "elapsed_ms":elapsed})
                .to_string(),
        );
        wake(listener);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accept_graph_names_and_never_option_values() {
        assert!(valid_name("/robot_1/camera/image"));
        for invalid in [
            "",
            "/",
            "relative",
            "/two//slashes",
            "/bad\n",
            "/0",
            "/x;y",
            "/bad/$x",
            "/a/..",
            "/\x1b[2J",
        ] {
            assert!(!valid_name(invalid), "{invalid:?}");
        }
        let slot = |args: &str| {
            Resource::for_arguments(
                &args
                    .split_ascii_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(slot("topic echo --once"), Some(Resource::Topic));
        assert_eq!(slot("topic echo --qos-reliability"), None);
        assert_eq!(
            slot("topic echo --qos-reliability reliable"),
            Some(Resource::Topic)
        );
        assert_eq!(slot("service call /run"), None);
        assert_eq!(slot("action send_goal"), Some(Resource::Action));
        assert_eq!(slot("node list"), None);
        assert_eq!(slot("param get /node"), None);
    }

    #[test]
    fn invalidate_stops_the_worker_and_drops_the_previous_environment() {
        let signal = Arc::new(AtomicBool::new(false));
        let mut state = State {
            environment: Some(Weak::new()),
            running: Some((Resource::Node, signal.clone())),
            last: Some(SnapshotData {
                resource: Resource::Topic,
                at: Instant::now(),
                result: Ok(vec!["/old".into()]),
            }),
            ..State::default()
        };
        state.invalidate();
        assert!(signal.load(Ordering::Acquire));
        assert!(state.running.is_none() && state.environment.is_none() && state.last.is_none());
    }
}
