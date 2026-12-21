//! One worker per shell. A scan can outlive an environment switch, but it
//! cannot publish into the next PATH. Only the most recent rescan is queued.
use super::*;
use std::sync::{Mutex, Weak, mpsc};
use std::time::Instant;

pub(super) const KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "CONDA_DEFAULT_ENV",
    "CONDA_EXE",
    "CONDA_ROOT",
    "CONDA_ENVS_PATH",
    "MAMBA_ROOT_PREFIX",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSAFEPATH",
    "AMENT_PREFIX_PATH",
    "COLCON_PREFIX_PATH",
    "ROS_DISTRO",
    "ROS_DOMAIN_ID",
    "ROS_LOCALHOST_ONLY",
    "ROS_AUTOMATIC_DISCOVERY_RANGE",
    "ROS_STATIC_PEERS",
    "ROS_DISCOVERY_SERVER",
    "ROS_SECURITY_ENABLE",
    "ROS_SECURITY_STRATEGY",
    "CYCLONEDDS_URI",
    "FASTRTPS_DEFAULT_PROFILES_FILE",
    "FASTDDS_DEFAULT_PROFILES_FILE",
    "RMW_IMPLEMENTATION",
    "LD_LIBRARY_PATH",
    "KUBECONFIG",
    "RUSTUP_HOME",
    "ANSIBLE_INVENTORY",
    "CARGO_HOME",
    "XDG_CONFIG_HOME",
];

pub(super) fn packet() -> String {
    KEYS.iter()
        .map(|k| {
            env::var(k)
                .ok()
                .filter(|s| !s.chars().any(char::is_control))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\t")
}

pub(super) type Writer = Arc<Mutex<UnixStream>>;
type Subscription = (u64, Weak<Mutex<UnixStream>>);

pub(super) struct Runtime {
    pub vars: Arc<BTreeMap<String, String>>,
    pub sources: Mutex<sources::SessionSources>,
}

pub(super) struct PendingIndex {
    generation: u64,
    seen: Arc<CommandIndex>,
}

struct State {
    runtime: Arc<Runtime>,
    index: Arc<CommandIndex>,
    generation: u64,
    pending: bool,
    awaiting_prompt: bool,
    watching: Option<Subscription>,
}

pub(super) struct Session {
    state: Arc<RwLock<State>>,
    rescan: mpsc::SyncSender<()>,
    native: mpsc::SyncSender<()>,
}

impl Session {
    pub fn new(report: PathBuf, awaiting_prompt: bool) -> Result<Self> {
        // Keep inherited variable names available for completion, but never
        // request or persist arbitrary values from the interactive shell.
        let vars = env::vars_os()
            .filter_map(|(k, v)| {
                let name = k.into_string().ok()?;
                let value = if KEYS.contains(&name.as_str()) {
                    v.into_string().ok()?
                } else {
                    String::new()
                };
                Some((name, value))
            })
            .collect();
        let state = Arc::new(RwLock::new(State {
            runtime: Arc::new(Runtime {
                vars: Arc::new(vars),
                sources: Mutex::default(),
            }),
            index: Arc::default(),
            generation: 0,
            pending: true,
            awaiting_prompt,
            watching: None,
        }));
        let worker = |name: &str, report: Option<PathBuf>| -> Result<mpsc::SyncSender<()>> {
            let (tx, rx) = mpsc::sync_channel(1);
            let scan = state.clone();
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    while rx.recv().is_ok() {
                        let (generation, path) = {
                            let live = scan.read().unwrap();
                            (
                                live.generation,
                                live.runtime.vars.get("PATH").cloned().unwrap_or_default(),
                            )
                        };
                        if let Some(report) = &report {
                            scan_path(&scan, generation, &path, report);
                        } else {
                            native_seed(&scan, generation, &path);
                        }
                    }
                })?;
            // pwsh prepends PSHOME on startup. Scanning the parent's PATH
            // first would overwrite the real warm cache on every launch.
            if !awaiting_prompt {
                tx.try_send(())?;
            }
            Ok(tx)
        };
        // A stalled mount can hold an old discovery inside stat even after
        // cancellation. A second, bounded lane supplies native names during
        // startup and switches without touching mounted drive directories.
        let native = worker("blueberry-native", None)?;
        let rescan = worker("blueberry-path", Some(report))?;
        Ok(Self {
            state,
            rescan,
            native,
        })
    }
    pub fn update(&self, payload: &str) -> Result<()> {
        let values: Vec<_> = payload.split('\t').collect();
        ensure!(
            values.len() == KEYS.len() && !values.iter().any(|s| s.chars().any(char::is_control)),
            "Invalid session data"
        );
        let mut s = self.state.write().unwrap();
        // Manual editors send a full packet on every invocation. Copy the
        // inherited map only on the first change, keeping in-flight queries
        // on the old snapshot even if several fields change together.
        let mut vars = s.runtime.vars.clone();
        for (&key, value) in KEYS.iter().zip(values) {
            if value.is_empty() {
                if vars.contains_key(key) {
                    Arc::make_mut(&mut vars).remove(key);
                }
            } else if vars.get(key).is_none_or(|old| old != value) {
                Arc::make_mut(&mut vars).insert(key.into(), value.into());
            }
        }
        let first_prompt = std::mem::take(&mut s.awaiting_prompt);
        if !first_prompt && Arc::ptr_eq(&vars, &s.runtime.vars) {
            return Ok(());
        }
        let mut old_index = None;
        if first_prompt || vars.get("PATH") != s.runtime.vars.get("PATH") {
            s.generation += 1;
            old_index = Some(std::mem::take(&mut s.index));
            s.pending = true;
            s.watching = None;
            let _ = self.native.try_send(());
            let _ = self.rescan.try_send(());
        }
        // In-flight queries finish with their own generation of provider caches.
        let runtime = Arc::new(Runtime {
            vars,
            sources: Mutex::default(),
        });
        let old_runtime = std::mem::replace(&mut s.runtime, runtime);
        drop(s);
        // Large indexes and provider caches may own thousands of allocations.
        // The new prompt can read its state while we retire the old one.
        drop((old_index, old_runtime));
        Ok(())
    }
    pub fn runtime(&self) -> Arc<Runtime> {
        self.state.read().unwrap().runtime.clone()
    }
    pub fn snapshot(&self) -> (Arc<Runtime>, Arc<CommandIndex>, Option<PendingIndex>) {
        let s = self.state.read().unwrap();
        let pending = s.pending.then(|| PendingIndex {
            generation: s.generation,
            seen: s.index.clone(),
        });
        (s.runtime.clone(), s.index.clone(), pending)
    }
    // Register after sending the first answer. A refresh that arrives before
    // that answer can be overwritten in a latest-frame-only editor. If the
    // index already advanced while rendering, request the next frame now.
    pub fn changed_or_watch(&self, seen: PendingIndex, id: u64, writer: &Writer) -> bool {
        let mut live = self.state.write().unwrap();
        if live.generation != seen.generation {
            return false;
        }
        if !Arc::ptr_eq(&live.index, &seen.seen) {
            return true;
        }
        live.watching = live.pending.then(|| (id, Arc::downgrade(writer)));
        false
    }
}

fn publish(state: &RwLock<State>, generation: u64, index: Arc<CommandIndex>, done: bool) -> bool {
    let (watch, previous) = {
        let mut s = state.write().unwrap();
        if generation != s.generation || !s.pending {
            return false;
        }
        let previous = std::mem::replace(&mut s.index, index);
        s.pending = !done;
        (s.watching.take(), previous)
    };
    // No polling while idle. The shell rechecks the revision before requerying.
    if let Some((id, writer)) = watch
        && let Some(out) = writer.upgrade()
    {
        let _ = writeln!(out.lock().unwrap(), "{id}\trefresh");
    }
    drop(previous);
    true
}

fn mounted(path: &str) -> bool {
    env::split_paths(path).any(|p| p.starts_with("/mnt"))
}

fn native_seed(state: &RwLock<State>, generation: u64, path: &str) {
    if !mounted(path) {
        return;
    }
    let mut seen = std::collections::BTreeSet::new();
    let Ok(native) = env::join_paths(
        env::split_paths(path)
            .filter(|p| p.is_absolute() && !p.starts_with("/mnt") && seen.insert(p.clone())),
    ) else {
        return;
    };
    let mut scan = crate::engine::Discovery::new(&native, "".as_ref());
    while !scan.step() {
        let s = state.read().unwrap();
        if !s.pending || !s.index.is_empty() || s.generation != generation {
            return;
        }
    }
    let index = scan.into_index();
    if !index.is_empty() {
        publish(state, generation, Arc::new(index), false);
    }
}

fn scan_path(state: &RwLock<State>, generation: u64, path: &str, report: &Path) {
    let started = Instant::now();
    let mut d = crate::engine::Discovery::new(path.as_ref(), "".as_ref());
    let cache = config::cache_dir().join("unix-commands.json");
    let persistent = cache.is_absolute() && env::split_paths(path).all(|p| p.is_absolute());
    let seed = persistent
        .then(|| d.unix_seed(&cache))
        .flatten()
        .map(Arc::new);
    let fast_lane = mounted(path);
    if let Some(seed) = &seed
        && !publish(state, generation, seed.clone(), false)
    {
        return;
    }
    // Publish an early native batch before slow mounted PATH entries.
    // Subsequent snapshots are less frequent to avoid repeated index copies.
    let mut interval = Duration::from_millis(6);
    let mut last = Instant::now();
    while !d.step() {
        if state.read().unwrap().generation != generation {
            return;
        }
        if !fast_lane && seed.is_none() && last.elapsed() >= interval {
            if !publish(state, generation, Arc::new(d.snapshot()), false) {
                return;
            }
            interval = Duration::from_millis(75);
            last = Instant::now();
        }
    }
    let index = Arc::new(d.into_index());
    let discovered = started.elapsed();
    if !publish(state, generation, index.clone(), true) {
        return;
    }
    let published = started.elapsed();
    if persistent
        && index.is_complete()
        && seed
            .as_ref()
            .is_none_or(|old| !old.same_executables(&index))
    {
        let _ = index.save(&cache);
    }
    // Keep the original end-to-end clock. Discovery includes any intermediate
    // snapshots. The final publication precedes optional disk persistence.
    let finished = started.elapsed();
    let metrics = serde_json::json!({
        "seed": seed.is_some(), "complete": index.is_complete(), "commands": index.len(),
        "scan_ms": finished.as_secs_f64()*1000.0,
        "discovery_ms": discovered.as_secs_f64()*1000.0,
        "publication_ms": (published - discovered).as_secs_f64()*1000.0,
        "persistence_ms": (finished - published).as_secs_f64()*1000.0,
    });
    let tmp = report.with_extension("tmp");
    if std::fs::write(&tmp, metrics.to_string()).is_ok() {
        let _ = std::fs::rename(tmp, report);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_index_refreshes_the_latest_edit_and_closes_the_publication_race() {
        let dir = tempfile::tempdir().unwrap();
        // Leave the worker parked until the first prompt. Publish controlled
        // batches here instead of relying on the speed of the filesystem.
        let session = Session::new(dir.path().join("index.json"), true).unwrap();
        let (tx, rx) = UnixStream::pair().unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let writer = Arc::new(Mutex::new(tx));
        for id in [11, 12] {
            let pending = session.snapshot().2.unwrap();
            assert!(!session.changed_or_watch(pending, id, &writer));
        }
        assert!(publish(&session.state, 0, Arc::default(), false));
        let mut message = String::new();
        BufReader::new(rx).read_line(&mut message).unwrap();
        assert_eq!(message, "12\trefresh\n");
        // Discovery finishes between taking the next snapshot and sending
        // its first frame. The sender must now request an immediate refresh.
        let pending = session.snapshot().2.unwrap();
        assert!(publish(&session.state, 0, Arc::default(), true));
        assert!(session.changed_or_watch(pending, 13, &writer));
        assert!(session.snapshot().2.is_none());
        assert!(session.state.read().unwrap().watching.is_none());
    }

    #[test]
    fn an_old_index_cannot_subscribe_after_a_path_switch() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session::new(dir.path().join("index.json"), true).unwrap();
        let pending = session.snapshot().2.unwrap();
        let (tx, _rx) = UnixStream::pair().unwrap();
        let mut fields = vec![""; KEYS.len()];
        fields[0] = dir.path().to_str().unwrap();
        session.update(&fields.join("\t")).unwrap();
        assert!(!session.changed_or_watch(pending, 9, &Arc::new(Mutex::new(tx))));
        assert!(session.state.read().unwrap().watching.is_none());
    }

    #[test]
    fn deferred_discovery_starts_exactly_once_even_if_the_path_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session::new(dir.path().join("index.json"), true).unwrap();
        let mut fields = vec![""; KEYS.len()];
        fields[0] = dir.path().to_str().unwrap();
        {
            let mut s = session.state.write().unwrap();
            assert!(s.awaiting_prompt);
            let mut vars = BTreeMap::new();
            vars.insert("PATH".to_owned(), fields[0].to_owned());
            s.runtime = Arc::new(Runtime {
                vars: Arc::new(vars),
                sources: Mutex::default(),
            });
        }
        assert!(session.update("invalid").is_err());
        assert!(session.state.read().unwrap().awaiting_prompt);
        session.update(&fields.join("\t")).unwrap();
        session.update(&fields.join("\t")).unwrap();
        let state = session.state.read().unwrap();
        assert!(!state.awaiting_prompt);
        assert_eq!(state.generation, 1);
    }

    #[test]
    fn stale_scan_and_environment_caches_cannot_cross_switches() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session::new(dir.path().join("index.json"), false).unwrap();
        let before = session.runtime();
        let mut fields = vec![""; KEYS.len()];
        fields[0] = dir.path().to_str().unwrap();
        fields[3] = "/new";
        session.update(&fields.join("\t")).unwrap();
        let after = session.runtime();
        assert!(!Arc::ptr_eq(&before, &after));
        assert!(!publish(&session.state, 0, Arc::default(), true));
        session.update(&fields.join("\t")).unwrap();
        assert!(Arc::ptr_eq(&after, &session.runtime()));
        fields[3] = "";
        session.update(&fields.join("\t")).unwrap();
        assert!(!session.runtime().vars.contains_key("CONDA_PREFIX"));
        assert_eq!(after.vars["CONDA_PREFIX"], "/new");
        assert!(session.update("unexpected\tdata").is_err());
        let cleared = session.runtime();
        fields[1] = "/other";
        fields[3] = "/another";
        fields[KEYS.len() - 1] = "/bad\nfield";
        assert!(session.update(&fields.join("\t")).is_err());
        assert!(Arc::ptr_eq(&cleared, &session.runtime()));
        fields[KEYS.len() - 1] = "";
        session.update(&fields.join("\t")).unwrap();
        let current = session.runtime();
        assert_eq!(current.vars["HOME"], "/other");
        assert_eq!(current.vars["CONDA_PREFIX"], "/another");
        assert!(!cleared.vars.contains_key("CONDA_PREFIX"));
        assert_eq!(after.vars["CONDA_PREFIX"], "/new");
    }
}
