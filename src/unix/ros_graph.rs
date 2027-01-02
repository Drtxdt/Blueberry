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
const REJOIN_WINDOW: Duration = Duration::from_secs(5);
type Wake = (u64, Weak<Mutex<UnixStream>>);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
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

#[derive(Default)]
struct Observation {
    names: Vec<String>,
    related: BTreeMap<Resource, Vec<String>>,
}

fn application_topic(name: &str) -> bool {
    !matches!(name, "/rosout" | "/parameter_events")
}

impl Observation {
    fn decode(kind: Resource, data: &str) -> Self {
        let mut observation = Self::default();
        for line in data.lines().take(4096) {
            if let Some((tag, name)) = line.split_once('\t') {
                if !valid_name(name) {
                    continue;
                }
                let peer = match (kind, tag) {
                    (Resource::Node, "topic") if application_topic(name) => Resource::Topic,
                    (Resource::Node, "service") => Resource::Service,
                    (Resource::Topic | Resource::Service | Resource::Action, "node") => {
                        Resource::Node
                    }
                    _ => continue,
                };
                observation
                    .related
                    .entry(peer)
                    .or_default()
                    .push(name.to_owned());
            } else if valid_name(line) {
                observation.names.push(line.to_owned());
            }
        }
        if observation.names.is_empty() {
            return Self::default();
        }
        for values in
            std::iter::once(&mut observation.names).chain(observation.related.values_mut())
        {
            values.sort_unstable();
            values.dedup();
        }
        observation
    }
}

#[derive(Default)]
struct Progress {
    last_stage: Option<(&'static str, u16)>,
    rejoin_started_ms: Option<u16>,
    rejoin_joined_ms: Option<u16>,
}

impl Progress {
    fn joining(&self) -> bool {
        matches!(
            self.last_stage,
            Some(("participant" | "second" | "rejoin", _))
        )
    }
}

fn stage_record(line: &str) -> Option<(&'static str, u16)> {
    const PHASES: [&str; 11] = [
        "imports",
        "init",
        "participant",
        "observation",
        "second",
        "rejoin",
        "joined",
        "resumed",
        "snapshot",
        "teardown",
        "exit",
    ];
    let (name, ms) = line.split_once(' ')?;
    let phase = PHASES.into_iter().find(|p| *p == name)?;
    Some((phase, ms.parse::<u16>().ok().filter(|ms| *ms <= 2000)?))
}

// Read only complete records. The process can be killed mid-write. Report
// fixed phases and their times, never the child's text or graph names.
fn read_progress(path: &Path) -> Progress {
    use std::io::Read;
    let mut progress = Progress::default();
    let mut data = String::new();
    if fs::File::open(path)
        .and_then(|f| f.take(256).read_to_string(&mut data))
        .is_ok()
        && let Some((complete, _)) = data.rsplit_once('\n')
    {
        for line in complete.lines() {
            progress.last_stage = stage_record(line);
            match progress.last_stage {
                Some(("rejoin", ms)) => progress.rejoin_started_ms = Some(ms),
                Some(("joined", ms)) if progress.rejoin_started_ms.is_some_and(|at| at <= ms) => {
                    progress.rejoin_joined_ms = Some(ms);
                }
                _ => {}
            }
        }
    }
    progress
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JoinHint {
    Retry,
    AfterEmptyTopic,
    FreshNodes,
}

fn collect(
    kind: Resource,
    vars: &BTreeMap<String, String>,
    stop: &AtomicBool,
    hint: Option<JoinHint>,
    stages: &mut Progress,
) -> Result<Observation, &'static str> {
    let dir = tempfile::tempdir().map_err(|_| "unavailable")?;
    let mut cmd = command(kind, vars).ok_or("not-sourced")?;
    let progress = dir.path().join("progress");
    cmd.arg(&progress)
        .arg("--cancel-on-eof")
        .env("HOME", dir.path())
        .env("ROS_HOME", dir.path());
    if let Some(hint) = hint {
        cmd.arg(match hint {
            JoinHint::Retry => "--rejoin",
            JoinHint::AfterEmptyTopic => "--after-empty-topic",
            JoinHint::FreshNodes => "--fresh-nodes",
        });
    }
    let capture =
        crate::bounded_process::capture_observer(cmd, stop, || read_progress(&progress).joining());
    // A topic observer can attempt a third join after seeing /rosout
    // even without a hint. Keep the attempt and its outcome distinguishable.
    if capture.is_err() || hint.is_some() || kind == Resource::Topic {
        *stages = read_progress(&progress);
    }
    let out = capture.map_err(|e| {
        if stop.load(Ordering::Relaxed) {
            // The process has stopped. Distinguish reaching the exit marker
            // from cancellation during participant creation or teardown.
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
    Ok(Observation::decode(kind, data))
}

struct SnapshotData {
    resource: Resource,
    at: Instant,
    result: Result<Vec<String>, &'static str>,
    application_topic_seen: bool,
}

#[derive(Default)]
struct State {
    // Cache policy only while a watcher is attached to the settings file.
    policy: Option<(bool, bool)>,
    worker: Option<mpsc::SyncSender<()>>,
    running: Option<(Resource, Arc<AtomicBool>)>,
    last: Option<SnapshotData>,
    // A participant can miss a peer seen by the previous one. Retain only
    // the preceding observation of the other type, with its original TTL.
    related: BTreeMap<Resource, (Instant, Vec<String>)>,
    listener: Option<Wake>,
    environment: Option<Weak<BTreeMap<String, String>>>,
}

impl State {
    fn invalidate(&mut self) {
        if let Some((_, stop)) = self.running.take() {
            stop.store(true, Ordering::Release);
        }
        self.last = None;
        self.related.clear();
        self.environment = None;
    }

    // A new participant can see an empty node graph just after a topic
    // lookup saw a publisher. Authorize another join, never reuse names
    // past their own TTL or after this environment was invalidated.
    fn node_after_topic(&self, kind: Resource, now: Instant) -> bool {
        kind == Resource::Node
            && self.last.as_ref().is_some_and(|last| {
                last.resource == Resource::Topic
                    && now.duration_since(last.at) < TTL
                    && last.application_topic_seen
            })
    }

    // Only the latest successful observation can supply a join hint.
    // Pass no names or editor text to the child. Visibility still checks
    // the original clock after the new lookup completes successfully.
    fn join_hint(&self, kind: Resource, now: Instant) -> Option<JoinHint> {
        if kind == Resource::Topic {
            // A node lookup can see an application topic before both new
            // participants miss it. Allow the existing final discovery
            // attempt even when the new view has no remote rosout.
            let last = self.last.as_ref()?;
            let (at, topics) = self.related.get(&kind)?;
            return (last.resource == Resource::Node
                && last.at == *at
                && now.duration_since(*at) < TTL
                && topics.iter().any(|name| application_topic(name)))
            .then_some(JoinHint::Retry);
        }
        if !self.node_after_topic(kind, now) {
            return None;
        }
        let recent = self.related.get(&kind).is_some_and(|(at, peers)| {
            peers.len() >= 2
                && now.duration_since(*at) <= Duration::from_millis(500)
                && self.last.as_ref().is_some_and(|last| last.at == *at)
        });
        Some(if recent {
            JoinHint::FreshNodes
        } else {
            JoinHint::Retry
        })
    }

    fn record(&mut self, kind: Resource, result: Result<Observation, &'static str>, at: Instant) {
        // A new lookup may use matching peers from the previous view, but
        // must never refresh their clock or carry other resource types over.
        self.related
            .retain(|peer, _| *peer == kind && result.is_ok());
        let result = result.map(|observation| {
            for (peer, entries) in observation.related {
                self.related.insert(peer, (at, entries));
            }
            observation.names
        });
        // Remember only whether a successful topic view included an
        // application topic, even if the previous node query supplied it.
        // A later node query may rejoin, but names keep their own clocks.
        let application_topic_seen = kind == Resource::Topic
            && result.as_ref().is_ok_and(|names| {
                self.visible(kind, names, at)
                    .any(|name| application_topic(name))
            });
        self.last = Some(SnapshotData {
            resource: kind,
            at,
            result,
            application_topic_seen,
        });
    }

    // Only supplement a completed, successful query. An error, a
    // cancelled query or an in-flight query must not expose cached peers.
    fn visible<'a>(
        &'a self,
        kind: Resource,
        names: &'a [String],
        now: Instant,
    ) -> impl Iterator<Item = &'a String> {
        let related = self
            .related
            .get(&kind)
            .filter(|(at, _)| now.duration_since(*at) < TTL)
            .into_iter()
            .flat_map(|(_, entries)| entries)
            .filter(|entry| names.binary_search(entry).is_err())
            .take(4096usize.saturating_sub(names.len()));
        // Equal prefix matches preserve this order in the menu. A partial
        // graph containing only /parameter_events must not make Tab choose
        // it ahead of a known application topic. Keep all primary entries.
        let system = move |name: &&String| kind == Resource::Topic && !application_topic(name);
        names
            .iter()
            .filter(move |name| !system(name))
            .chain(related)
            .chain(names.iter().filter(system))
    }
}

fn wake(listener: Option<Wake>) -> bool {
    if let Some((id, socket)) = listener
        && let Some(socket) = socket.upgrade()
        && let Ok(mut out) = socket.lock()
    {
        return writeln!(out, "{id}\trefresh").is_ok();
    }
    false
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
            let mut application_seen = false;
            for name in s.visible(kind, names, Instant::now()) {
                application_seen |= kind != Resource::Topic || application_topic(name);
                if !name.starts_with(prefix) {
                    continue;
                }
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
            // A manual request can finish successfully with only /rosout
            // and /parameter_events. Distinguish that from filtering out
            // known application names. Never add diagnostics as candidates.
            if client.is_none() && rows.candidates.is_empty() && rows.error.is_none() {
                rows.error = Some(
                    match (application_seen, kind, english) {
                        (true, _, true) => "No ROS 2 names match. Shorten the prefix.",
                        (true, _, false) => "没有匹配的 ROS 2 名称，请缩短前缀。",
                        (false, Resource::Topic, true) => {
                            "No application topics found. Check the publisher and ROS_DOMAIN_ID."
                        }
                        (false, Resource::Topic, false) => {
                            "未发现应用话题，请检查发布者和 ROS_DOMAIN_ID。"
                        }
                        (false, _, true) => {
                            "No ROS 2 resources of this kind found. Check ROS_DOMAIN_ID."
                        }
                        (false, _, false) => "未发现此类 ROS 2 资源，请检查 ROS_DOMAIN_ID。",
                    }
                    .into(),
                );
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

fn should_rejoin(kind: Resource, discarded_at: Option<Instant>, now: Instant) -> bool {
    kind == Resource::Topic && discarded_at.is_some_and(|at| now.duration_since(at) < REJOIN_WINDOW)
}

// A second, uncached topic lookup within the result TTL can follow a
// domain change. Permit the same bounded third join as after cancellation
// if the preceding successful view contained no application topics. Only
// the time survives, never any names or the previous environment.
#[derive(Default)]
struct EmptyTopic(Option<Instant>);

impl EmptyTopic {
    fn record(&mut self, counts: Option<(usize, usize)>, at: Instant) {
        self.0 = (counts == Some((0, 0))).then_some(at);
    }

    fn take_for(&mut self, kind: Resource, now: Instant) -> bool {
        let at = self.0.take();
        kind == Resource::Topic && at.is_some_and(|at| now.duration_since(at) < TTL)
    }
}

// A single lazily created worker consumes the most recent request. The
// capacity-one signal cannot grow into a queue of obsolete ROS processes.
fn run(weak: Weak<Mutex<State>>, report: PathBuf, changes: mpsc::Receiver<()>) {
    // Only the immediately following live lookup can use this hint. Never
    // retain a name, domain or environment from the discarded observation.
    let mut discarded_at = None;
    let mut empty_topic = EmptyTopic::default();
    while changes.recv().is_ok() {
        let Some(state) = weak.upgrade() else { return };
        let (kind, stop, vars, prior_hint) = {
            let mut s = state.lock().unwrap();
            let Some((kind, stop)) = s.running.clone() else {
                continue;
            };
            let Some(vars) = s.environment.as_ref().and_then(Weak::upgrade) else {
                s.invalidate();
                continue;
            };
            (kind, stop, vars, s.join_hint(kind, Instant::now()))
        };
        let start = Instant::now();
        let mut stages = Progress::default();
        let after_cancel = should_rejoin(kind, discarded_at.take(), start);
        let after_empty = empty_topic.take_for(kind, start);
        let node_after_topic = kind == Resource::Node && prior_hint.is_some();
        let hint = prior_hint
            .or(after_empty.then_some(JoinHint::AfterEmptyTopic))
            .or(after_cancel.then_some(JoinHint::Retry));
        let result = collect(kind, &vars, &stop, hint, &mut stages);
        let elapsed = start.elapsed().as_millis();
        let mut topic_counts = None;
        let mut node_counts = None;
        let mut additional_services = None;
        let (status, observed, listener) = {
            let mut state = state.lock().unwrap();
            if stop.load(Ordering::Acquire)
                || !state
                    .running
                    .as_ref()
                    .is_some_and(|(_, current)| Arc::ptr_eq(current, &stop))
            {
                discarded_at = Some(Instant::now());
                ("discarded", None, None)
            } else {
                state.running = None;
                let status = result.as_ref().err().copied().unwrap_or("ready");
                // Count validated names before prefix filtering and before
                // supplementing names from another resource's observation.
                let observed = result.as_ref().ok().map(|o| o.names.len());
                let at = Instant::now();
                state.record(kind, result, at);
                if matches!(kind, Resource::Topic | Resource::Service | Resource::Node)
                    && let Some(SnapshotData {
                        result: Ok(names), ..
                    }) = &state.last
                {
                    let additional = state.visible(kind, names, at).count() - names.len();
                    if kind == Resource::Topic {
                        let direct = names.iter().filter(|n| application_topic(n)).count();
                        topic_counts = Some((direct, additional));
                        empty_topic.record(topic_counts, at);
                    } else if kind == Resource::Node {
                        let age = state
                            .related
                            .get(&kind)
                            .map(|(seen, _)| at.duration_since(*seen).as_millis());
                        node_counts = Some((additional, age));
                    } else {
                        additional_services = Some(additional);
                    }
                }
                (status, observed, state.listener.clone())
            }
        };
        let refresh_sent = wake(listener);
        // A successful socket write does not prove the menu was displayed.
        // Never include resource names, editor input or environment values.
        let mut event = serde_json::json!({
            "resource": kind.family(), "status": status, "elapsed_ms": elapsed,
            "observed": observed, "refresh_sent": refresh_sent
        });
        if let Some((direct, additional)) = topic_counts {
            event["application_topics"] = direct.into();
            event["additional_topics"] = additional.into();
        }
        if let Some(additional) = additional_services {
            event["additional_services"] = additional.into();
        }
        if let Some((additional, age)) = node_counts {
            event["additional_nodes"] = additional.into();
            event["related_nodes_age_ms"] = serde_json::json!(age);
            event["node_after_topic"] = node_after_topic.into();
            event["fresh_nodes_hint"] = (prior_hint == Some(JoinHint::FreshNodes)).into();
        }
        if kind == Resource::Topic {
            event["topic_after_cancel"] = after_cancel.into();
            event["topic_after_empty"] = after_empty.into();
            event["topic_after_node"] = prior_hint.is_some().into();
        }
        if node_counts.is_some() || kind == Resource::Topic {
            event["rejoin_started_ms"] = serde_json::json!(stages.rejoin_started_ms);
            event["rejoin_joined_ms"] = serde_json::json!(stages.rejoin_joined_ms);
        }
        if matches!(status, "timeout" | "discarded")
            && let Some((phase, ms)) = stages.last_stage
        {
            event["last_stage"] = phase.into();
            event["stage_started_ms"] = ms.into();
        }
        let _ = fs::write(&report, event.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_hint_is_limited_to_the_next_recent_topic_lookup() {
        let at = Instant::now();
        assert!(!should_rejoin(Resource::Topic, None, at));
        assert!(should_rejoin(Resource::Topic, Some(at), at + TTL));
        for kind in [Resource::Node, Resource::Service, Resource::Action] {
            assert!(!should_rejoin(kind, Some(at), at));
        }
        assert!(!should_rejoin(
            Resource::Topic,
            Some(at),
            at + REJOIN_WINDOW
        ));
    }

    #[test]
    fn only_one_fresh_uncached_topic_can_follow_a_view_without_applications() {
        let at = Instant::now();
        let mut empty = EmptyTopic::default();
        assert!(!empty.take_for(Resource::Topic, at));
        for counts in [None, Some((0, 1)), Some((1, 0)), Some((1, 1))] {
            empty.record(counts, at);
            assert!(!empty.take_for(Resource::Topic, at));
        }
        for kind in [Resource::Node, Resource::Service, Resource::Action] {
            empty.record(Some((0, 0)), at);
            assert!(!empty.take_for(kind, at));
            assert!(!empty.take_for(Resource::Topic, at));
        }
        empty.record(Some((0, 0)), at);
        assert!(!empty.take_for(Resource::Topic, at + TTL));
        empty.record(Some((0, 0)), at);
        let before_expiry = at + TTL - Duration::from_millis(1);
        assert!(empty.take_for(Resource::Topic, before_expiry));
        assert!(!empty.take_for(Resource::Topic, before_expiry));
    }

    #[test]
    fn node_rejoin_needs_a_current_application_topic_in_the_same_environment() {
        let at = Instant::now();
        let mut state = State::default();
        let topic = Resource::Topic;
        let node = Resource::Node;
        let record = |text| Ok(Observation::decode(topic, text));
        for result in [
            Err("timeout"),
            record(""),
            record("/rosout\n/parameter_events"),
        ] {
            state.record(topic, result, at);
            assert!(!state.node_after_topic(node, at));
        }
        state.record(topic, record("/camera"), at);
        assert!(state.node_after_topic(node, at));
        assert!(!state.node_after_topic(node, at + TTL));
        for other in [topic, Resource::Service, Resource::Action] {
            assert!(!state.node_after_topic(other, at));
        }
        state.invalidate();
        assert!(!state.node_after_topic(node, at));
        state.record(Resource::Service, Ok(Observation::default()), at);
        assert!(!state.node_after_topic(node, at));
    }

    #[test]
    fn only_a_current_node_view_with_an_application_topic_can_request_topic_rediscovery() {
        let mut state = State::default();
        let at = Instant::now();
        let node = Resource::Node;
        let topic = Resource::Topic;
        let record = |s| Ok(Observation::decode(node, s));
        let seen = || record("/orchard\ntopic\t/fruit");
        for result in [
            Err("timeout"),
            record("/orchard"),
            record("topic\t/fruit"),
            record("/orchard\ntopic\t/rosout\ntopic\t/parameter_events"),
            record("/orchard\nservice\t/fruit"),
        ] {
            state.record(node, result, at);
            assert_eq!(state.join_hint(topic, at), None);
        }
        state.record(node, seen(), at);
        assert_eq!(state.join_hint(topic, at), Some(JoinHint::Retry));
        for other in [node, Resource::Service, Resource::Action] {
            assert_eq!(state.join_hint(other, at), None);
        }
        let before = at + TTL - Duration::from_millis(1);
        assert_eq!(state.join_hint(topic, before), Some(JoinHint::Retry));
        assert_eq!(state.join_hint(topic, at + TTL), None);
        state.record(
            topic,
            Ok(Observation::decode(topic, "/parameter_events")),
            before,
        );
        assert_eq!(state.join_hint(topic, before), None);
        assert_eq!(state.visible(topic, &[], at + TTL).count(), 0);
        state.record(node, seen(), at + TTL);
        state.record(node, Err("timeout"), at + TTL);
        assert_eq!(state.join_hint(topic, at + TTL), None);
        state.record(node, seen(), at + TTL);
        state.invalidate();
        assert_eq!(state.join_hint(topic, at + TTL), None);
    }

    #[test]
    fn a_supplemented_topic_allows_rediscovery_without_extending_any_name() {
        let mut state = State::default();
        let start = Instant::now();
        let node = Resource::Node;
        let topic = Resource::Topic;
        let initial = || Ok(Observation::decode(node, "/plant\ntopic\t/fruit\n"));
        let partial = || Ok(Observation::decode(topic, "/parameter_events\n"));
        state.record(node, initial(), start);
        // The partial topic result included /fruit at completion. The
        // user can visit another menu before asking for its publisher.
        let at = start + Duration::from_millis(1618);
        state.record(topic, partial(), at);
        let now = start + TTL + Duration::from_millis(40);
        let names = state.last.as_ref().unwrap().result.as_ref().unwrap();
        assert_eq!(state.visible(topic, names, now).count(), 1);
        assert_eq!(state.join_hint(node, now), Some(JoinHint::Retry));
        assert_eq!(state.join_hint(node, at + TTL), None);
        state.record(node, Ok(Observation::default()), now);
        assert_eq!(state.visible(node, &[], now).count(), 0);
        assert_eq!(state.join_hint(node, now), None);

        // A topic that was already stale at completion cannot authorize a join.
        state.record(node, initial(), start);
        state.record(topic, partial(), start + TTL);
        assert_eq!(state.join_hint(node, start + TTL), None);
        state.record(node, initial(), start);
        state.record(topic, partial(), at);
        state.invalidate();
        assert_eq!(state.join_hint(node, now), None);
    }

    #[test]
    fn fresh_nodes_need_multiple_distinct_peers_and_a_recent_topic_observation() {
        let at = Instant::now();
        let mut state = State::default();
        let topic = Resource::Topic;
        let node = Resource::Node;
        let seen = |s| Ok(Observation::decode(topic, s));
        state.record(topic, seen("/map\nnode\t/a\nnode\t/a"), at);
        assert_eq!(state.join_hint(node, at), Some(JoinHint::Retry));
        state.record(topic, seen("/rosout\nnode\t/a\nnode\t/b"), at);
        assert_eq!(state.join_hint(node, at), None);
        state.record(topic, seen("/map\nnode\t/a\nnode\t/b"), at);
        let until = at + Duration::from_millis(500);
        assert_eq!(state.join_hint(node, until), Some(JoinHint::FreshNodes));
        assert_eq!(state.join_hint(Resource::Service, until), None);
        assert_eq!(
            state.join_hint(node, until + Duration::from_millis(1)),
            Some(JoinHint::Retry)
        );
        assert_eq!(state.join_hint(node, at + TTL), None);
        state.record(node, Ok(Observation::default()), until);
        assert_eq!(state.visible(node, &[], until).count(), 2);
        assert_eq!(state.visible(node, &[], at + TTL).count(), 0);
        state.record(topic, seen("/map\nnode\t/a\nnode\t/b"), until);
        state.invalidate();
        assert_eq!(state.join_hint(node, until), None);
    }

    #[test]
    fn interrupted_observer_only_reports_a_complete_known_phase() {
        let dir = tempfile::tempdir().unwrap();
        let progress = dir.path().join("progress");
        assert_eq!(read_progress(&progress).last_stage, None);
        for (input, expected) in [
            (
                "imports 0\nparticipant 91\nobservation 9",
                Some(("participant", 91)),
            ),
            ("rejoin 903\n", Some(("rejoin", 903))),
            (
                "participant 26\nteardown 507\nexit ",
                Some(("teardown", 507)),
            ),
            ("imports 0\nexit 404\n", Some(("exit", 404))),
            ("exit 1892\n", Some(("exit", 1892))),
            ("private 1000\n", None),
            ("participant 1000 private\n", None),
            ("init 2001\n", None),
            ("observation -1\n", None),
            ("teardown 1000", None),
        ] {
            fs::write(&progress, input).unwrap();
            assert_eq!(read_progress(&progress).last_stage, expected);
        }
    }

    #[test]
    fn only_a_participant_constructor_can_use_remaining_shutdown_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("progress");
        assert!(!read_progress(&file).joining());
        for stage in ["participant", "second", "rejoin"] {
            fs::write(&file, format!("{stage} 440\n")).unwrap();
            assert!(read_progress(&file).joining());
            for next in [
                "observation",
                "resumed",
                "joined",
                "teardown",
                "exit",
                "bad",
            ] {
                fs::write(&file, format!("{stage} 440\n{next} 490\n")).unwrap();
                assert!(!read_progress(&file).joining());
            }
        }
        fs::write(&file, "imports 0\nparticipant 25").unwrap();
        assert!(!read_progress(&file).joining());
    }

    #[test]
    fn rejoin_diagnostics_distinguish_attempt_and_created_participant() {
        let dir = tempfile::tempdir().unwrap();
        let progress = dir.path().join("progress");
        for (input, expected) in [
            (
                "rejoin 802\njoined 830\nresumed 831\nexit 1600\n",
                (Some(802), Some(830)),
            ),
            ("rejoin 805\nresumed 835\n", (Some(805), None)),
            ("rejoin 805\njoined 83", (Some(805), None)),
            ("joined 830\n", (None, None)),
            ("rejoin 802\njoined 100\n", (Some(802), None)),
            ("rejoin 802\njoined 2001\n", (Some(802), None)),
            ("private rejoin 80\njoined 88\n", (None, None)),
        ] {
            fs::write(&progress, input).unwrap();
            let stages = read_progress(&progress);
            assert_eq!(
                (stages.rejoin_started_ms, stages.rejoin_joined_ms),
                expected
            );
        }
    }

    #[test]
    fn refresh_reports_only_successful_socket_writes() {
        let (client, mut reader) = UnixStream::pair().unwrap();
        let owner = Arc::new(Mutex::new(client));
        let weak = Arc::downgrade(&owner);
        assert!(!wake(None));
        assert!(wake(Some((42, weak.clone()))));
        let mut data = [0; 11];
        std::io::Read::read_exact(&mut reader, &mut data).unwrap();
        assert_eq!(&data, b"42\trefresh\n");
        drop(reader);
        assert!(!wake(Some((43, weak.clone()))));
        drop(owner);
        assert!(!wake(Some((44, weak))));
    }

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
    #[cfg(target_os = "linux")]
    fn manual_topic_misses_distinguish_a_partial_graph_from_a_prefix_miss() {
        let dir = tempfile::tempdir().unwrap();
        let graph = Graph::new(
            dir.path().join("settings.toml"),
            dir.path().join("ros2.json"),
        );
        let vars = Arc::new(BTreeMap::from([("ROS_DISTRO".into(), "jazzy".into())]));
        let at = Instant::now();
        {
            let mut state = graph.state.lock().unwrap();
            state.policy = Some((true, false));
            state.environment = Some(Arc::downgrade(&vars));
            state.record(
                Resource::Topic,
                Ok(Observation::decode(
                    Resource::Topic,
                    "/rosout\n/parameter_events\n",
                )),
                at,
            );
        }
        let manual = |prefix, english| {
            let mut rows = Completion::default();
            graph.project(Resource::Topic, &vars, None, &mut rows, english, prefix);
            assert!(!rows.pending);
            rows
        };
        let missed = manual("/xyz", false);
        assert!(missed.candidates.is_empty());
        assert!(missed.error.unwrap().contains("未发现应用话题"));
        assert!(
            manual("/xyz", true)
                .error
                .unwrap()
                .contains("ROS_DOMAIN_ID")
        );
        assert!(manual("/ros", false).error.is_none());

        let (stream, _peer) = UnixStream::pair().unwrap();
        let writer = Arc::new(Mutex::new(stream));
        let mut inline = Completion::default();
        graph.project(
            Resource::Topic,
            &vars,
            Some((1, &writer)),
            &mut inline,
            false,
            "/xyz",
        );
        assert!(inline.error.is_none() && inline.candidates.is_empty());

        graph
            .state
            .lock()
            .unwrap()
            .related
            .insert(Resource::Topic, (at, vec!["/camera".into()]));
        assert!(manual("/xyz", true).error.unwrap().contains("Shorten"));
        assert!(manual("/xyz", false).error.unwrap().contains("缩短前缀"));
        let camera = manual("/cam", false);
        assert!(camera.error.is_none());
        assert_eq!(camera.candidates[0].label, "/camera");
        assert!(graph.state.lock().unwrap().worker.is_none());
    }

    #[test]
    fn related_nodes_are_typed_deduplicated_and_expire_on_their_original_deadline() {
        let at = Instant::now();
        let mut state = State::default();
        let topics = Observation::decode(
            Resource::Topic,
            "/fruit\nnode\t/grower\nnode\t/listener\nnode\t/grower\nnode\t/invalid name\nnode\t/bad\t/api\n",
        );
        assert_eq!(topics.names, ["/fruit"]);
        assert_eq!(topics.related[&Resource::Node], ["/grower", "/listener"]);
        state.record(Resource::Topic, Ok(topics), at);
        assert_eq!(state.visible(Resource::Topic, &[], at).count(), 0);
        let nodes = Observation::decode(Resource::Node, "/listener\nnode\t/not_from_a_peer\n");
        assert!(nodes.related.is_empty());
        state.record(Resource::Node, Ok(nodes), at + Duration::from_millis(1600));
        let names = state.last.as_ref().unwrap().result.as_ref().unwrap();
        let visible = |age| {
            state
                .visible(Resource::Node, names, at + age)
                .map(String::as_str)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            visible(TTL - Duration::from_millis(1)),
            ["/listener", "/grower"]
        );
        assert_eq!(visible(TTL), ["/listener"]);
        state.record(Resource::Node, Err("timeout"), at);
        assert!(state.related.is_empty());
        let empty = Observation::decode(Resource::Service, "node\t/ghost\n");
        assert!(empty.related.is_empty());
    }

    #[test]
    fn node_topics_can_fill_a_partial_topic_graph_only_in_the_same_window() {
        let start = Instant::now();
        let mut state = State::default();
        let peers = || {
            Observation::decode(
                Resource::Node,
                "/plant\ntopic\t/fruit\ntopic\t/fruit\ntopic\t/rosout\ntopic\t/parameter_events\ntopic\t/bad name\n",
            )
        };
        let own = Observation::decode(Resource::Topic, "/parameter_events\ntopic\t/foreign\n");
        assert!(own.related.is_empty());
        assert_eq!(peers().related[&Resource::Topic], ["/fruit"]);
        assert!(
            Observation::decode(Resource::Node, "topic\t/orphan\n")
                .related
                .is_empty()
        );
        state.record(Resource::Node, Ok(peers()), start);
        let at = start + Duration::from_millis(1650);
        state.record(Resource::Topic, Ok(own), at);
        let names = state.last.as_ref().unwrap().result.as_ref().unwrap();
        assert_eq!(
            state
                .visible(Resource::Topic, names, at)
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["/fruit", "/parameter_events"]
        );
        let mixed = Observation::decode(Resource::Topic, "/rosout\n/pear\n/parameter_events\n");
        assert_eq!(
            state
                .visible(Resource::Topic, &mixed.names, at)
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["/pear", "/fruit", "/parameter_events", "/rosout"]
        );
        assert_eq!(
            state
                .visible(Resource::Topic, &["/fruit".into()], at)
                .count(),
            1
        );
        assert_eq!(state.visible(Resource::Service, &[], at).count(), 0);
        assert_eq!(
            state.visible(Resource::Topic, names, start + TTL).count(),
            1
        );
        state.record(Resource::Topic, Err("timeout"), at);
        assert!(state.related.is_empty());
        state.record(Resource::Node, Ok(peers()), start);
        state.record(Resource::Service, Ok(Observation::default()), at);
        assert!(state.related.is_empty());
    }

    #[test]
    fn only_successful_service_queries_can_use_a_recent_node_view() {
        let start = Instant::now();
        let peers = || {
            Observation::decode(
                Resource::Node,
                "/plant\ntopic\t/fruit\nservice\t/water\nservice\t/water\nservice\t/bad name\nservice\t/injected\t/other\n",
            )
        };
        let mut state = State::default();
        state.record(Resource::Node, Ok(peers()), start);
        assert_eq!(state.related.len(), 2);
        let at = start + Duration::from_millis(1613);
        let direct = Observation::decode(Resource::Service, "service\t/invalid_source\n");
        assert!(direct.related.is_empty());
        state.record(Resource::Service, Ok(direct), at);
        let names = state.last.as_ref().unwrap().result.as_ref().unwrap();
        assert!(names.is_empty());
        let visible = |at| {
            state
                .visible(Resource::Service, names, at)
                .map(String::as_str)
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(at), ["/water"]);
        assert!(visible(start + TTL).is_empty());
        assert_eq!(
            state
                .visible(Resource::Service, &["/water".into()], at)
                .count(),
            1
        );
        assert_eq!(state.visible(Resource::Topic, &[], at).count(), 0);

        state.record(Resource::Node, Ok(peers()), start);
        state.record(Resource::Service, Err("timeout"), at);
        assert!(state.related.is_empty());
        for (kind, data) in [
            (Resource::Node, "service\t/orphan\n"),
            (Resource::Topic, "/fruit\nservice\t/foreign\n"),
            (Resource::Action, "/move\nservice\t/foreign\n"),
        ] {
            assert!(Observation::decode(kind, data).related.is_empty());
        }
    }

    #[test]
    fn invalidate_stops_the_worker_and_drops_the_previous_environment() {
        let signal = Arc::new(AtomicBool::new(false));
        let mut state = State {
            environment: Some(Weak::new()),
            running: Some((Resource::Node, signal.clone())),
            related: BTreeMap::from([
                (
                    Resource::Node,
                    (Instant::now(), vec!["/previous_domain".into()]),
                ),
                (
                    Resource::Topic,
                    (Instant::now(), vec!["/previous_topic".into()]),
                ),
                (
                    Resource::Service,
                    (Instant::now(), vec!["/previous_service".into()]),
                ),
            ]),
            last: Some(SnapshotData {
                resource: Resource::Topic,
                at: Instant::now(),
                result: Ok(vec!["/old".into()]),
                application_topic_seen: true,
            }),
            ..State::default()
        };
        state.invalidate();
        assert!(signal.load(Ordering::Acquire));
        assert!(state.running.is_none() && state.environment.is_none() && state.last.is_none());
        assert!(state.related.is_empty());
    }
}
