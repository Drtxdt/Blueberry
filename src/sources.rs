//! Two latest-request workers for project and directory snapshots.
use crate::{
    engine,
    model::{Candidate, InputContext},
    paths::PathCache,
    providers::{self, ProjectQuery, ProviderCache},
    ranking,
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    thread,
};

#[derive(Clone, PartialEq, Eq)]
pub struct SourceRequest {
    pub revision: u64,
    pub line: String,
    pub cursor: usize,
    pub context: InputContext,
    pub cwd: PathBuf,
    pub environment: Arc<BTreeMap<String, String>>,
    pub argument_mode: crate::invocation::ArgumentMode,
    pub paths: bool,
    pub directories_only: bool,
    pub project: bool,
    pub provider: Option<String>,
    pub declaration: Option<crate::sdk::Definition>,
    pub fuzzy: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Project,
    Paths,
    Invalidated,
}
pub struct SourceUpdate {
    pub revision: u64,
    pub kind: SourceKind,
    pub candidates: Vec<Candidate>,
    pub incomplete: bool,
    pub scan_pending: bool,
    pub diagnostics: Vec<String>,
    /// Actionable message for the menu; other diagnostics remain in source status.
    pub menu_diagnostic: Option<String>,
    pub project_root: Option<PathBuf>,
    pub elapsed: std::time::Duration,
    pub generation: u64,
    pub watch_paths: Vec<PathBuf>,
    pub recursive_watch_paths: Vec<PathBuf>,
    #[cfg(test)]
    project_cache_hit: bool,
}
impl SourceUpdate {
    fn empty(revision: u64, kind: SourceKind) -> Self {
        Self {
            revision,
            kind,
            candidates: Vec::new(),
            incomplete: false,
            scan_pending: false,
            diagnostics: Vec::new(),
            menu_diagnostic: None,
            project_root: None,
            elapsed: std::time::Duration::ZERO,
            generation: 0,
            watch_paths: Vec::new(),
            recursive_watch_paths: Vec::new(),
            #[cfg(test)]
            project_cache_hit: false,
        }
    }
}
#[derive(Default)]
struct Queue {
    pending: Option<(SourceRequest, Arc<AtomicBool>, u64)>,
    running: Option<Arc<AtomicBool>>,
    // Only a project result delivered to the host can certify a newly
    // cached snapshot. Static replies do not install project watches.
    watched_generation: Option<u64>,
    stop: bool,
}
type Mailbox = Arc<(Mutex<Queue>, Condvar)>;
type Callback = Arc<dyn Fn(SourceUpdate) + Send + Sync>;
pub struct Sources {
    lanes: [Mailbox; 2],
    epochs: [Arc<AtomicU64>; 2],
    invalidated_domains: Arc<AtomicU8>,
    last: Option<SourceRequest>,
    _watcher: Option<RecommendedWatcher>,
    watched_cwd: Option<PathBuf>,
    /// Paths currently registered with notify and whether each registration
    /// is recursive. Keeping the mode lets a later provider upgrade a
    /// non-recursive watch (for example the request cwd) without being
    /// incorrectly skipped as an already-watched path.
    watch_modes: HashMap<PathBuf, bool>,
    watch_domains: Arc<Mutex<HashMap<PathBuf, u8>>>,
    generation: u64,
    local_workspace: Option<PathBuf>,
    watches_changed: bool,
}

// Ignore generated subtrees relative to each active watch. A workspace may
// itself be under "target", or explicitly watch a path within a dependency.
fn invalidation_mask(paths: &[PathBuf], domains: &HashMap<PathBuf, u8>) -> u8 {
    if paths.is_empty() {
        return 0b11;
    }
    let mut mask = 0;
    for changed in paths {
        let mut known = false;
        for (root, domain) in domains {
            if let Ok(relative) = changed.strip_prefix(root) {
                known = true;
                // A Git ref can itself be named "target" or "node_modules".
                if !root.ends_with(".git")
                    && relative.components().any(|part| {
                        matches!(
                            part.as_os_str().to_str(),
                            Some("target" | "node_modules" | ".blueberry")
                        )
                    })
                {
                    continue;
                }
            } else if root.starts_with(changed) {
                known = true;
            } else {
                continue;
            }
            mask |= *domain;
        }
        if !known {
            return 0b11;
        }
    }
    mask
}

impl Sources {
    pub fn new(callback: impl Fn(SourceUpdate) + Send + Sync + 'static) -> Self {
        let callback: Callback = Arc::new(callback);
        let epochs: [Arc<AtomicU64>; 2] = std::array::from_fn(|_| Arc::new(AtomicU64::new(0)));
        let lanes =
            std::array::from_fn(|_| Arc::new((Mutex::new(Queue::default()), Condvar::new())));
        for (index, lane) in lanes.iter().enumerate() {
            let lane = lane.clone();
            let callback = callback.clone();
            let epoch = epochs[index].clone();
            thread::spawn(move || run_lane(index, lane, epoch, callback));
        }
        let invalidated_domains = Arc::new(AtomicU8::new(0));
        let invalidated = invalidated_domains.clone();
        let watch_domains = Arc::new(Mutex::new(HashMap::<PathBuf, u8>::new()));
        let watched = watch_domains.clone();
        let notify = callback.clone();
        let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
            let mask = match result {
                Ok(event) if event.kind.is_access() => return,
                Ok(event) => watched
                    .lock()
                    .map_or(0b11, |domains| invalidation_mask(&event.paths, &domains)),
                Err(_) => 0b11,
            };
            if mask == 0 {
                return;
            }
            invalidated.fetch_or(mask, Ordering::Relaxed);
            notify(SourceUpdate::empty(0, SourceKind::Invalidated));
        })
        .ok();
        Self {
            lanes,
            epochs,
            invalidated_domains,
            last: None,
            _watcher: watcher,
            watched_cwd: None,
            watch_modes: HashMap::new(),
            watch_domains,
            generation: 0,
            local_workspace: None,
            watches_changed: false,
        }
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn submit(&mut self, request: SourceRequest, force: bool) {
        self.dispatch(request, force, None);
    }

    /// Return disabled providers as already complete. The host can merge
    /// static results without waking workers or sending a duplicate menu.
    pub(crate) fn submit_active(
        &mut self,
        request: SourceRequest,
        force: bool,
    ) -> [Option<SourceUpdate>; 2] {
        let mut ready = [None, None];
        self.dispatch(request, force, Some(&mut ready));
        ready
    }

    fn dispatch(
        &mut self,
        request: SourceRequest,
        force: bool,
        mut ready: Option<&mut [Option<SourceUpdate>; 2]>,
    ) {
        // While the menu is closed the host can consume a watch event
        // without dispatching a forced refresh. Apply the pending mask
        // before allowing any subsequent request to reuse a snapshot.
        let domains = self.invalidated_domains.swap(0, Ordering::Relaxed);
        if !force && domains == 0 && self.last.as_ref() == Some(&request) {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        if force || domains != 0 {
            for (index, epoch) in self.epochs.iter().enumerate() {
                if domains == 0 || domains & (1 << index) != 0 {
                    epoch.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        if self.watched_cwd.as_ref() != Some(&request.cwd) {
            self.clear_watches();
            // Watch current directory non-recursively. Project roots and
            // Git directories are added when a provider identifies them.
            if self.watch_path(&request.cwd, false) {
                self.watched_cwd = Some(request.cwd.clone());
                self.watch_domains
                    .lock()
                    .unwrap()
                    .insert(request.cwd.clone(), 0b11);
            }
        }
        // The planner routes switch/checkout through the generic Git
        // provider as well as scoped ref providers. Cover the ordinary
        // checkout before the first read. Let Git resolve other roots.
        if request.project
            && request.declaration.is_none()
            && matches!(
                request.provider.as_deref(),
                Some("git" | "git.branches" | "git.refs" | "git.tags")
            )
            && self.watched_cwd.as_ref() == Some(&request.cwd)
            && request
                .context
                .arguments
                .first()
                .is_some_and(|arg| !arg.starts_with('-'))
            && !["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"]
                .iter()
                .any(|key| {
                    request.environment.contains_key(*key) || std::env::var_os(key).is_some()
                })
        {
            let git = request.cwd.join(".git");
            if !self.watch_modes.contains_key(&git)
                && git.symlink_metadata().is_ok_and(|m| m.is_dir())
                && self.watch_path(&git, true)
            {
                self.watch_domains.lock().unwrap().insert(git, 0b01);
            }
        }
        self.watches_changed = false;
        for (slot, lane) in self.lanes.iter().enumerate() {
            let (lock, wake) = &**lane;
            let mut queue = lock.lock().unwrap();
            if let Some(cancel) = queue.running.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            if let Some((_, cancel, _)) = queue.pending.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            if let Some(parts) = ready.as_deref_mut()
                && ![request.project, request.paths][slot]
            {
                let mut empty = SourceUpdate::empty(
                    request.revision,
                    [SourceKind::Project, SourceKind::Paths][slot],
                );
                empty.generation = self.generation;
                parts[slot] = Some(empty);
                continue;
            }
            queue.pending = Some((
                request.clone(),
                Arc::new(AtomicBool::new(false)),
                self.generation,
            ));
            wake.notify_one();
        }
        self.last = Some(request);
    }
    // A static edit has no replacement project. Keep an existing watch on
    // this checkout's Git metadata across those edits, but never retain
    // external roots, linked repositories or a recursive worktree watch.
    fn watching_only_checkout_metadata(&self) -> bool {
        let Some(cwd) = &self.watched_cwd else {
            return false;
        };
        let Some((git, _)) = self
            .watch_modes
            .iter()
            .find(|(path, deep)| **deep && path.ends_with(".git"))
        else {
            return false;
        };
        let Some(root) = git.parent() else {
            return false;
        };
        cwd.starts_with(root)
            && self.watch_modes.get(root) == Some(&false)
            && self.watch_modes.get(cwd) == Some(&false)
            && self
                .watch_modes
                .keys()
                .all(|p| p == cwd || p == root || p == git)
    }

    // Keep at most one small set of manifest and target directories
    // while editing a static command in the same workspace. Resolve new
    // registrations once to exclude symlinks to external package trees.
    fn local_workspace_watches(&self, root: &std::path::Path) -> bool {
        const MAX_RETAINED_WATCHES: usize = 32;
        if self.watch_modes.len() > MAX_RETAINED_WATCHES
            || self.watch_modes.get(root) != Some(&false)
            || !self
                .watched_cwd
                .as_ref()
                .is_some_and(|cwd| cwd.starts_with(root))
        {
            return false;
        }
        let Ok(real_root) = root.canonicalize() else {
            return false;
        };
        self.watch_modes.iter().all(|(path, deep)| {
            let Ok(relative) = path.strip_prefix(root) else {
                return false;
            };
            if *deep && relative != std::path::Path::new(".git") {
                return false;
            }
            path == root
                || path
                    .canonicalize()
                    .is_ok_and(|real| real == real_root.join(relative))
        })
    }

    pub fn set_provider_watches(
        &mut self,
        root: Option<&std::path::Path>,
        paths: &[PathBuf],
        recursive_paths: &[PathBuf],
    ) {
        if root.is_none()
            && paths.is_empty()
            && recursive_paths.is_empty()
            && self.last.as_ref().is_some_and(|request| !request.project)
            && (self.local_workspace.is_some() || self.watching_only_checkout_metadata())
        {
            return;
        }
        let mut desired = HashMap::<PathBuf, bool>::new();
        let mut domains = HashMap::<PathBuf, u8>::new();
        if let Some(cwd) = self.watched_cwd.as_ref() {
            desired.insert(cwd.clone(), false);
            domains.insert(cwd.clone(), 0b11);
        }
        // Manifests are in the root; Git metadata is watched separately.
        // Do not recursively subscribe to build outputs or dependencies.
        if let Some(root) = root {
            desired.entry(root.to_path_buf()).or_insert(false);
            domains.entry(root.to_path_buf()).or_insert(0b01);
            let git = root.join(".git");
            let git = if git.is_file() {
                std::fs::read_to_string(&git).ok().and_then(|s| {
                    s.trim()
                        .strip_prefix("gitdir:")
                        .map(|p| root.join(p.trim()))
                })
            } else {
                Some(git)
            };
            if let Some(git) = git.filter(|p| p.is_dir()) {
                desired.insert(git.clone(), true);
                domains.insert(git.clone(), 0b01);
                if let Ok(common) = std::fs::read_to_string(git.join("commondir")) {
                    let common = git.join(common.trim());
                    desired.insert(common.clone(), true);
                    domains.insert(common, 0b01);
                }
            }
        }
        for path in paths {
            desired.entry(path.clone()).or_insert(false);
            domains.entry(path.clone()).or_insert(0b01);
        }
        for path in recursive_paths {
            desired.insert(path.clone(), true);
            domains.entry(path.clone()).or_insert(0b01);
        }

        // Registering a watch cannot cover a change between the read
        // and registration. Remember the gap even if more path results
        // arrive for this generation. Only the next fill can be reused.
        let unchanged = self.watch_modes == desired;
        self.watches_changed |= !unchanged;
        let same_workspace = self.local_workspace.as_deref() == root && root.is_some() && unchanged;
        let stale = self
            .watch_modes
            .iter()
            .filter(|(path, recursive)| desired.get(*path) != Some(*recursive))
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        self.unwatch_paths(stale);
        let mut covered = true;
        for (path, recursive) in desired {
            covered &= self.watch_path(&path, recursive);
        }
        if !covered {
            // A failed registration is also a gap, even without a removal.
            self.epochs[0].fetch_add(1, Ordering::Relaxed);
        }
        *self.watch_domains.lock().unwrap() = domains;
        if covered
            && !self.watches_changed
            && self.last.as_ref().is_some_and(|request| request.project)
        {
            self.lanes[0].0.lock().unwrap().watched_generation = Some(self.generation);
        }
        self.local_workspace = root
            .filter(|root| {
                covered
                    && recursive_paths.is_empty()
                    && self.last.as_ref().is_some_and(|request| {
                        request.project
                            && request.declaration.is_none()
                            && matches!(request.context.command.as_str(), "cargo" | "npm" | "pnpm")
                    })
                    && (same_workspace || self.local_workspace_watches(root))
            })
            .map(std::path::Path::to_path_buf);
    }

    fn watch_path(&mut self, path: &std::path::Path, recursive: bool) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        if let Some(existing) = self.watch_modes.get(path).copied() {
            if existing || !recursive {
                return true;
            }
            // notify does not reliably replace a registration in place. Drop
            // the old non-recursive registration before upgrading it.
            self.unwatch_paths(vec![path.to_path_buf()]);
        }
        let Some(watcher) = self._watcher.as_mut() else {
            return false;
        };
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        if watcher.watch(path, mode).is_ok() {
            self.watch_modes.insert(path.to_path_buf(), recursive);
            true
        } else {
            false
        }
    }

    fn unwatch_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        // The next project query cannot reuse a snapshot from before a
        // gap in coverage. A new target may appear while another command
        // is active, even if the working directory itself never changes.
        self.epochs[0].fetch_add(1, Ordering::Relaxed);
        for path in paths {
            if let Some(watcher) = self._watcher.as_mut() {
                let _ = watcher.unwatch(&path);
            }
            self.watch_modes.remove(&path);
        }
    }

    fn clear_watches(&mut self) {
        self.unwatch_paths(self.watch_modes.keys().cloned().collect());
        self.watch_domains.lock().unwrap().clear();
        self.watched_cwd = None;
        self.local_workspace = None;
    }

    pub fn cancel(&mut self) {
        self.last = None;
        for lane in &self.lanes {
            let mut queue = lane.0.lock().unwrap();
            if let Some(cancel) = queue.running.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            if let Some((_, cancel, _)) = queue.pending.take() {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    }
}
impl Drop for Sources {
    fn drop(&mut self) {
        self.cancel();
        for lane in &self.lanes {
            lane.0.lock().unwrap().stop = true;
            lane.1.notify_all();
        }
    }
}

fn run_lane(index: usize, lane: Mailbox, epoch: Arc<AtomicU64>, callback: Callback) {
    let mut paths = PathCache::default();
    let mut projects = ProviderCache::new();
    let mut observed_epoch = 0;
    let mut needs_watches = None;
    loop {
        let ((request, cancel, generation), watched_generation) = {
            let (lock, wake) = &*lane;
            let mut queue = lock.lock().unwrap();
            while !queue.stop && queue.pending.is_none() {
                queue = wake.wait(queue).unwrap();
            }
            if queue.stop {
                return;
            }
            let pair = queue.pending.take().unwrap();
            queue.running = Some(pair.1.clone());
            (pair, queue.watched_generation)
        };
        // The previous fill may have been superseded before registration.
        // Discard just that write. An actual change to the watch set still
        // invalidates all project entries via the epoch below.
        if let Some((previous, write)) = needs_watches.take()
            && watched_generation != Some(previous)
        {
            projects.discard(write);
        }
        loop {
            let current_epoch = epoch.load(Ordering::Acquire);
            if observed_epoch != current_epoch {
                paths.invalidate();
                projects.clear();
                observed_epoch = current_epoch;
            }
            let (mut update, filled) =
                collect_lane(index, &request, &cancel, &mut paths, &mut projects);
            needs_watches = filled.map(|write| (generation, write));
            let continue_scan = update.scan_pending;
            update.generation = generation;
            if !cancel.load(Ordering::Relaxed) {
                callback(update);
            }
            if index != 1 || !continue_scan || cancel.load(Ordering::Relaxed) {
                break;
            }
            thread::yield_now();
        }
    }
}

/// Synchronous diagnostics use exactly the same sources as the live host.
pub fn collect_once(request: &SourceRequest) -> [SourceUpdate; 2] {
    SessionSources::default().collect(request)
}

#[cfg(target_os = "linux")]
mod git_refs;

fn project_query(request: &SourceRequest) -> ProjectQuery {
    ProjectQuery {
        revision: request.revision,
        command: request.context.command.clone(),
        args: request.context.arguments.clone(),
        prefix: request.context.prefix.clone(),
        cwd: request.cwd.clone(),
        environment: (*request.environment).clone(),
        provider: request.provider.clone(),
    }
}

/// Reuse directory scans and complete provider snapshots for a short burst of
/// edits. Directory scans recheck metadata. A fixed deadline bounds project
/// staleness even during continuous typing. Linux can additionally watch Git
/// refs on a local filesystem. SDK projections still validate their content.
pub(crate) struct SessionSources {
    paths: PathCache,
    projects: ProviderCache,
    epoch: Option<std::time::Instant>,
    #[cfg(target_os = "linux")]
    git_refs: git_refs::Cache,
}

impl Default for SessionSources {
    fn default() -> Self {
        Self {
            paths: PathCache::final_only(),
            projects: ProviderCache::default(),
            epoch: None,
            #[cfg(target_os = "linux")]
            git_refs: git_refs::Cache::default(),
        }
    }
}

impl SessionSources {
    pub(crate) fn collect(&mut self, request: &SourceRequest) -> [SourceUpdate; 2] {
        let cancel = AtomicBool::new(false);
        // A one-shot query does not need a watch.
        #[cfg(target_os = "linux")]
        let reusable = self.epoch.is_some();
        if self
            .epoch
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(250))
        {
            self.projects.invalidate_all();
            self.epoch = Some(std::time::Instant::now());
        }
        let projects = &mut self.projects;
        #[cfg(target_os = "linux")]
        let mut uncached;
        #[cfg(target_os = "linux")]
        let projects = if reusable
            && request.project
            && request.declaration.is_none()
            && request.context.command == "git"
            && let Some(root) = providers::refs_only_root(&project_query(request))
        {
            // A ref can be renamed between two identical edits inside the
            // ordinary project TTL. Only reuse a watched ref snapshot.
            uncached = ProviderCache::new();
            self.git_refs.for_root(root).unwrap_or(&mut uncached)
        } else {
            projects
        };
        let (project, _) = collect_lane(0, request, &cancel, &mut self.paths, projects);
        let path = loop {
            let (update, _) =
                collect_lane(1, request, &cancel, &mut self.paths, &mut self.projects);
            if !update.scan_pending {
                break update;
            }
        };
        [project, path]
    }
}

// Return only new cache writes, never reads of previously watched entries.
fn collect_lane(
    index: usize,
    request: &SourceRequest,
    cancel: &AtomicBool,
    paths: &mut PathCache,
    projects: &mut ProviderCache,
) -> (SourceUpdate, Option<providers::CacheWrite>) {
    let mut filled = None;
    let started = std::time::Instant::now();
    let mut update = SourceUpdate::empty(
        request.revision,
        if index == 0 {
            SourceKind::Project
        } else {
            SourceKind::Paths
        },
    );
    if index == 0 && request.project {
        let query = project_query(request);
        let result = if let Some(def) = request.declaration.as_ref() {
            crate::sdk::collect(def, &query, cancel)
        } else if let Some(cached) = projects.get_project(&query) {
            #[cfg(test)]
            {
                update.project_cache_hit = true;
            }
            cached
        } else if let Some((filtered, write)) = projects.matching(&query, cancel) {
            #[cfg(test)]
            {
                update.project_cache_hit =
                    write.is_none() && !filtered.incomplete && !cancel.load(Ordering::Relaxed);
            }
            filled = write;
            filtered
        } else {
            let result = providers::collect_snapshot(&query, cancel);
            if !cancel.load(Ordering::Relaxed)
                && !result.incomplete
                && projects.insert_project(&query, result.clone())
            {
                filled = Some(providers::CacheWrite::Project(providers::project_key(
                    &query,
                )));
            }
            result
        };
        let leading = providers::query_value_prefix(&query);
        let attached = if query.prefix.starts_with('-') {
            query
                .prefix
                .find('=')
                .map(|i| query.prefix[..i + 1].to_owned())
                .unwrap_or_default()
        } else {
            String::new()
        };
        for candidate in result.candidates {
            let mut value = candidate.value;
            if !leading.is_empty() && !value.starts_with(&leading) {
                value = format!("{leading}{value}");
            }
            if !attached.is_empty() && !value.starts_with(&attached) {
                value = format!("{attached}{value}");
            }
            if ranking::match_class(&value, &request.context.prefix, request.fuzzy).is_none() {
                continue;
            }
            update.candidates.push(Candidate {
                label: value.clone(),
                insert_text: engine::format_value_with_mode(
                    &value,
                    &request.line,
                    &request.context,
                    request.cursor,
                    request.argument_mode,
                ),
                description: candidate.description,
                kind: candidate.kind,
                id: format!("{}:{value}", candidate.source),
                source: candidate.source,
                append_space: false,
                ..Default::default()
            });
        }
        update.incomplete = result.incomplete;
        update.diagnostics = result.diagnostics;
        if update.incomplete {
            update.menu_diagnostic = update.diagnostics.first().cloned();
        }
        update.project_root = result.project_root;
        update.watch_paths = result.watch_paths;
        update.recursive_watch_paths = result.recursive_watch_paths;
    } else if index == 1 && request.paths {
        let result = paths.complete_with_mode(
            &request.line,
            request.cursor,
            &request.context,
            &request.cwd,
            &request.environment,
            request.directories_only,
            cancel,
            request.argument_mode,
        );
        update.candidates = result.candidates;
        update.incomplete = result.incomplete;
        update.scan_pending = result.scan_pending;
        update.menu_diagnostic = result.diagnostic;
        update
            .diagnostics
            .extend(update.menu_diagnostic.iter().cloned());
    }
    update.elapsed = started.elapsed();
    (update, filled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::mpsc::{self, Receiver},
        time::{Duration, Instant},
    };

    fn wait_for_invalidated(receiver: &Receiver<SourceUpdate>) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "notify did not invalidate sources");
            if receiver
                .recv_timeout(remaining)
                .is_ok_and(|update| update.kind == SourceKind::Invalidated)
            {
                return;
            }
        }
    }

    fn drain_invalidations(receiver: &Receiver<SourceUpdate>) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            while receiver.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(10));
        }
        while receiver.try_recv().is_ok() {}
    }

    #[test]
    fn latest_request_gets_complete_directory_snapshot_and_cancel_stops_followups() {
        let root = tempfile::tempdir().unwrap();
        for index in 0..1_200 {
            std::fs::write(root.path().join(format!("file{index:04}")), "").unwrap();
        }
        let (send, recv) = mpsc::channel();
        // Stop the worker after the first page. Without this handshake a
        // fast worker can warm the entire snapshot before revision 50 is
        // submitted, in which case there is no partial update to observe.
        let (resume, paused) = mpsc::channel();
        let paused = Mutex::new(paused);
        let mut sources = Sources::new(move |update| {
            let first_page = update.revision == 1 && update.kind == SourceKind::Paths;
            let _ = send.send(update);
            if first_page {
                let _ = paused.lock().unwrap().recv_timeout(Duration::from_secs(5));
            }
        });
        let mut request = SourceRequest {
            revision: 1,
            line: String::new(),
            cursor: 0,
            context: InputContext::default(),
            cwd: root.path().into(),
            environment: Arc::new(BTreeMap::new()),
            argument_mode: crate::invocation::ArgumentMode::PowerShell,
            paths: true,
            directories_only: false,
            project: false,
            declaration: None,
            provider: None,
            fuzzy: false,
        };
        // The synchronous path consumes the same pages without materializing
        // partial candidates. The asynchronous worker below must publish them.
        let mut sync = SessionSources::default();
        let (first, _) = collect_lane(
            1,
            &request,
            &AtomicBool::new(false),
            &mut sync.paths,
            &mut sync.projects,
        );
        assert!(first.scan_pending && first.candidates.is_empty());
        let [_, final_page] = sync.collect(&request);
        assert!(!final_page.incomplete && !final_page.scan_pending);
        assert_eq!(final_page.candidates.len(), 1_200);
        sources.submit(request.clone(), false);
        loop {
            let update = recv.recv_timeout(Duration::from_secs(5)).unwrap();
            if update.kind == SourceKind::Paths {
                assert_eq!(update.revision, 1);
                assert!(update.scan_pending);
                break;
            }
        }
        for revision in 2..=50 {
            request.revision = revision;
            sources.submit(request.clone(), false);
        }
        resume.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut complete = false;
        let mut partial = false;
        while let Ok(update) =
            recv.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        {
            if update.kind == SourceKind::Paths {
                assert_eq!(update.revision, 50, "superseded scan published a page");
                if update.scan_pending {
                    partial |= !update.candidates.is_empty() && update.candidates.len() < 1_200;
                } else {
                    assert_eq!(update.candidates.len(), 1_200);
                    assert!(!update.incomplete);
                    complete = true;
                    break;
                }
            }
        }
        assert!(
            partial,
            "large directory did not publish a partial snapshot"
        );
        assert!(complete);
        sources.cancel();
        std::fs::write(root.path().join("file9999"), "").unwrap();
        request.revision = 51;
        sources.submit(request, true);
        loop {
            let update = recv
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            if update.revision == 51 && update.kind == SourceKind::Paths {
                if update.scan_pending {
                    continue;
                }
                assert_eq!(update.candidates.len(), 1_201);
                break;
            }
        }
    }

    #[test]
    fn generated_paths_are_relative_to_each_watched_root() {
        let root = PathBuf::from("target/worktree");
        let explicit = root.join("node_modules/example");
        let domains = HashMap::from([(root.clone(), 0b01), (explicit.clone(), 0b10)]);
        let mask = |path| invalidation_mask(&[path], &domains);
        assert_eq!(mask(root.join("src/lib.rs")), 0b01);
        assert_eq!(mask(root.join("target/debug/app")), 0);
        assert_eq!(mask(root.join(".blueberry/state.json")), 0);
        assert_eq!(mask(root.join("node_modules/other/package.json")), 0);
        assert_eq!(mask(explicit.join("package.json")), 0b10);
        assert_eq!(mask(root.clone()), 0b11);
        assert_eq!(mask(PathBuf::from("elsewhere")), 0b11);
        assert_eq!(invalidation_mask(&[], &domains), 0b11);
        assert_eq!(
            invalidation_mask(
                &[root.join("target/tmp"), root.join("Cargo.toml")],
                &domains
            ),
            0b01
        );
    }

    #[test]
    fn git_ref_names_are_not_ignored_as_build_output() {
        let git = PathBuf::from("worktree/.git");
        let domains = HashMap::from([(git.clone(), 0b01)]);
        for name in ["target", "node_modules/fix", "topic/target/part"] {
            let head = git.join("refs/heads").join(name);
            assert_eq!(invalidation_mask(&[head], &domains), 0b01);
        }
    }

    #[test]
    fn git_metadata_stays_live_during_static_edits_in_the_same_checkout() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let git = root.join(".git");
        let refs = git.join("refs/heads");
        let subdir = root.join("src");
        fs::create_dir_all(&refs).unwrap();
        fs::create_dir(&subdir).unwrap();
        let (send, receiver) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind == SourceKind::Invalidated {
                let _ = send.send(update);
            }
        });
        let mut request = SourceRequest {
            revision: 1,
            line: "git".into(),
            cursor: 3,
            context: InputContext::default(),
            cwd: root.to_path_buf(),
            environment: Arc::new(BTreeMap::new()),
            argument_mode: crate::invocation::ArgumentMode::PowerShell,
            paths: false,
            directories_only: false,
            project: false,
            declaration: None,
            provider: None,
            fuzzy: false,
        };
        for cwd in [root, subdir.as_path()] {
            request.cwd = cwd.to_owned();
            request.revision += 1;
            sources.submit_active(request.clone(), false);
            sources.set_provider_watches(Some(root), std::slice::from_ref(&git), &[]);
            request.revision += 1;
            sources.submit_active(request.clone(), false);
            // The request may have consumed a real notification for .git.
            // Switching to a static watch set must not introduce another gap.
            let epoch = sources.epochs[0].load(Ordering::Relaxed);
            sources.set_provider_watches(None, &[], &[]);
            assert_eq!(sources.watch_modes.get(&git), Some(&true));
            assert_eq!(sources.epochs[0].load(Ordering::Relaxed), epoch);
            assert_eq!(sources.watch_modes.get(cwd), Some(&false));
        }
        drain_invalidations(&receiver);
        fs::write(refs.join("target"), "updated").unwrap();
        wait_for_invalidated(&receiver);
        let epoch = sources.epochs[0].load(Ordering::Relaxed);
        sources.submit_active(request.clone(), true);
        assert_ne!(sources.epochs[0].load(Ordering::Relaxed), epoch);

        // A recursive status watch must still be dropped, even in the same repo.
        let tree = root.to_path_buf();
        sources.set_provider_watches(Some(root), &[], std::slice::from_ref(&tree));
        assert_eq!(sources.watch_modes.get(root), Some(&true));
        sources.set_provider_watches(None, &[], &[]);
        assert_eq!(sources.watch_modes, HashMap::from([(subdir, false)]));

        sources.set_provider_watches(Some(root), std::slice::from_ref(&git), &[]);
        let other = tempfile::tempdir().unwrap();
        request.cwd = other.path().to_owned();
        request.revision += 1;
        sources.submit_active(request, false);
        assert!(!sources.watch_modes.contains_key(&git));
        sources.set_provider_watches(Some(root), std::slice::from_ref(&git), &[]);
        sources.set_provider_watches(None, &[], &[]);
        assert!(!sources.watch_modes.contains_key(&git));
    }

    #[test]
    fn failed_project_watch_registration_does_not_leave_a_reusable_cache() {
        let base = tempfile::tempdir().unwrap();
        let mut sources = Sources::new(|_| {});
        sources._watcher = None;
        let epoch = sources.epochs[0].load(Ordering::Relaxed);
        sources.set_provider_watches(Some(base.path()), &[], &[]);
        assert_ne!(sources.epochs[0].load(Ordering::Relaxed), epoch);
        assert!(sources.watch_modes.is_empty());
    }

    fn git_checkout() -> tempfile::TempDir {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .current_dir(root)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", root.join("empty-config"))
                .args([
                    "-c",
                    "user.name=Blueberry Test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success());
        };
        git(&["init", "-q", "--template=", "--initial-branch=main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "fixture"]);
        base
    }

    fn project_updates() -> (Sources, Receiver<SourceUpdate>, Receiver<SourceUpdate>) {
        let (send, updates) = mpsc::channel();
        let (events, notices) = mpsc::channel();
        let sources = Sources::new(move |update| match update.kind {
            SourceKind::Project => {
                let _ = send.send(update);
            }
            SourceKind::Invalidated => {
                let _ = events.send(update);
            }
            SourceKind::Paths => {}
        });
        (sources, updates, notices)
    }

    fn planned_git_request(root: &std::path::Path, line: &str, revision: u64) -> SourceRequest {
        let index = engine::CommandIndex::discover_with_env(
            std::ffi::OsStr::new(""),
            std::ffi::OsStr::new(".EXE"),
        );
        let (_, request) = crate::completion::plan(
            &index,
            crate::spec_catalog::Catalog::builtin(),
            line,
            line.len(),
            root,
            None,
            revision,
            Arc::new(BTreeMap::new()),
            true,
            true,
            &BTreeMap::new(),
        );
        assert!(request.project && request.declaration.is_none());
        assert_eq!(request.provider.as_deref(), Some("git"));
        request
    }

    #[test]
    fn planned_switch_reuses_the_first_snapshot_after_cancel() {
        let base = git_checkout();
        let root = base.path();
        let refs = root.join(".git/refs/heads");
        // A delayed setup notification can invalidate the first snapshot.
        // Observe the final rename independently before starting Sources.
        // Neither warm the provider nor clear a live invalidation mask.
        {
            let (sent, ready) = mpsc::sync_channel(1);
            let mut setup =
                notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                    if let Ok(event) = result
                        && !event.kind.is_access()
                        && event.paths.iter().any(|p| p.ends_with("topic-zero"))
                    {
                        let _ = sent.try_send(());
                    }
                })
                .unwrap();
            setup.watch(&refs, RecursiveMode::NonRecursive).unwrap();
            let staging = refs.join("topic-zero.lock");
            fs::copy(refs.join("main"), &staging).unwrap();
            fs::rename(staging, refs.join("topic-zero")).unwrap();
            ready
                .recv_timeout(Duration::from_secs(5))
                .expect("fixture ref was not published");
        }
        // Check the fixture before subscribing. On Windows the first stat
        // after setup can deliver directory changes for these two paths.
        assert!(root.join(".git/objects").is_dir());
        assert!(refs.is_dir());
        let (mut sources, recv, notices) = project_updates();
        for (revision, line) in [(1, "git switch topic-"), (2, "git switch topic-z")] {
            sources.submit_active(planned_git_request(root, line, revision), false);
            assert_eq!(sources.watch_modes.get(&root.join(".git")), Some(&true));
            let result = recv.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(result.revision, revision);
            assert!(!result.incomplete);
            assert!(result.candidates.iter().any(|c| c.label == "topic-zero"));
            assert_eq!(
                result.project_cache_hit,
                revision == 2,
                "revision {revision}, project epoch {}, pending mask {}",
                sources.epochs[0].load(Ordering::Relaxed),
                sources.invalidated_domains.load(Ordering::Relaxed)
            );
            sources.set_provider_watches(
                result.project_root.as_deref(),
                &result.watch_paths,
                &result.recursive_watch_paths,
            );
            assert_eq!(
                sources.lanes[0].0.lock().unwrap().watched_generation,
                Some(result.generation)
            );
            sources.cancel();
        }
        // A real rename while the menu is closed must invalidate the hit,
        // even for a repeat of the exact same planned switch.
        fs::rename(refs.join("topic-zero"), refs.join("topic-zen")).unwrap();
        wait_for_invalidated(&notices);
        sources.submit_active(planned_git_request(root, "git switch topic-z", 3), false);
        let changed = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(changed.revision, 3);
        assert!(!changed.incomplete && !changed.project_cache_hit);
        assert!(changed.candidates.iter().any(|c| c.label == "topic-zen"));
        assert!(!changed.candidates.iter().any(|c| c.label == "topic-zero"));
    }

    #[test]
    fn redirected_switch_does_not_prewatch_the_local_checkout() {
        let base = git_checkout();
        let root = base.path();
        let (mut sources, recv, _) = project_updates();
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        sources.submit_active(
            planned_git_request(root, "git -C nested switch ma", 1),
            false,
        );
        assert!(!sources.watch_modes.contains_key(&root.join(".git")));
        let first = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!first.incomplete && first.candidates.iter().any(|c| c.label == "main"));
        sources.set_provider_watches(
            first.project_root.as_deref(),
            &first.watch_paths,
            &first.recursive_watch_paths,
        );
        assert_ne!(
            sources.lanes[0].0.lock().unwrap().watched_generation,
            Some(first.generation)
        );
    }

    #[test]
    fn changes_while_menu_is_cancelled_reach_next_git_query() {
        let base = git_checkout();
        let root = base.path();
        let (mut sources, results, invalidations) = project_updates();
        let line = "git switch topic";
        let mut request = SourceRequest {
            revision: 0,
            line: line.into(),
            cursor: line.len(),
            context: InputContext {
                command: "git".into(),
                arguments: vec!["switch".into()],
                prefix: "topic".into(),
                ..Default::default()
            },
            cwd: root.to_path_buf(),
            environment: Arc::new(BTreeMap::new()),
            argument_mode: crate::invocation::ArgumentMode::PowerShell,
            paths: false,
            directories_only: false,
            project: true,
            provider: Some("git.branches".into()),
            declaration: None,
            fuzzy: false,
        };
        let mut query_and_close = |expected: &[&str]| {
            request.revision += 1;
            sources.submit_active(request.clone(), false);
            assert_eq!(sources.watch_modes.get(&root.join(".git")), Some(&true));
            let result = results.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(result.revision, request.revision);
            assert!(!result.incomplete);
            let names: Vec<_> = result.candidates.iter().map(|c| c.label.as_str()).collect();
            assert_eq!(names, expected);
            sources.set_provider_watches(result.project_root.as_deref(), &result.watch_paths, &[]);
            sources.cancel();
        };
        query_and_close(&[]);
        // The host can consume the wakeup while there is no active query.
        // No forced resubmission will be made for that notification.
        let refs = root.join(".git/refs/heads");
        fs::copy(refs.join("main"), refs.join("topic-old")).unwrap();
        wait_for_invalidated(&invalidations);
        query_and_close(&["topic-old"]);
        drain_invalidations(&invalidations);
        fs::rename(refs.join("topic-old"), refs.join("topic-new")).unwrap();
        wait_for_invalidated(&invalidations);
        query_and_close(&["topic-new"]);
        drain_invalidations(&invalidations);
        fs::remove_file(refs.join("topic-new")).unwrap();
        wait_for_invalidated(&invalidations);
        query_and_close(&[]);
    }

    #[test]
    fn recursive_provider_watch_invalidates_nested_files_and_prunes_old_roots() {
        let base = tempfile::tempdir().unwrap();
        let first = base.path().join("target/first");
        let second = base.path().join("second");
        let first_nested = first.join("nested");
        fs::create_dir_all(&first_nested).unwrap();
        fs::create_dir_all(&second).unwrap();
        let (send, receiver) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind == SourceKind::Invalidated {
                let _ = send.send(update);
            }
        });
        let request = SourceRequest {
            revision: 1,
            line: String::new(),
            cursor: 0,
            context: InputContext::default(),
            cwd: base.path().to_path_buf(),
            environment: Arc::new(BTreeMap::new()),
            argument_mode: crate::invocation::ArgumentMode::PowerShell,
            paths: false,
            directories_only: false,
            project: false,
            declaration: None,
            provider: None,
            fuzzy: false,
        };
        sources.submit(request, false);
        sources.set_provider_watches(Some(&first), &[], &[]);
        // watch_project starts with a precise root watch. The recursive
        // provider request must upgrade that registration for nested status
        // paths rather than being skipped as a duplicate.
        sources.set_provider_watches(Some(&first), &[], std::slice::from_ref(&first));

        fs::write(first_nested.join("changed.txt"), "changed").unwrap();
        wait_for_invalidated(&receiver);
        drain_invalidations(&receiver);

        sources.set_provider_watches(Some(&second), &[], &[]);
        fs::write(first_nested.join("after-prune.txt"), "stale").unwrap();
        assert!(
            receiver.recv_timeout(Duration::from_millis(400)).is_err(),
            "an old provider root remained watched after moving worktrees"
        );

        fs::write(second.join("manifest.toml"), "new").unwrap();
        wait_for_invalidated(&receiver);
    }

    #[test]
    fn static_queries_complete_inline_and_reactivate_only_requested_sources() {
        let root = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind != SourceKind::Invalidated {
                let _ = tx.send(update);
            }
        });
        let mut request = SourceRequest {
            revision: 1,
            line: "git".into(),
            cursor: 3,
            context: InputContext::default(),
            cwd: root.path().to_path_buf(),
            environment: Arc::new(BTreeMap::new()),
            argument_mode: crate::invocation::ArgumentMode::PowerShell,
            paths: false,
            directories_only: false,
            project: false,
            declaration: None,
            provider: None,
            fuzzy: false,
        };
        let parts = sources.submit_active(request.clone(), false);
        for (slot, part) in parts.into_iter().enumerate() {
            let part = part.unwrap();
            assert_eq!(part.generation, sources.generation());
            assert_eq!(part.revision, 1);
            assert_eq!(part.kind, [SourceKind::Project, SourceKind::Paths][slot]);
            assert!(!part.scan_pending && !part.incomplete && part.candidates.is_empty());
        }
        request.revision += 1;
        request.paths = true;
        let [project, paths] = sources.submit_active(request, false);
        assert!(project.is_some() && paths.is_none());
        let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(result.kind, SourceKind::Paths);
        assert_eq!(result.revision, 2);
        assert_eq!(result.generation, sources.generation());
    }

    #[test]
    fn filtered_module_snapshots_keep_other_prefixes_and_fuzzy_edits_independent() {
        let root = tempfile::tempdir().unwrap();
        for name in ["orchid", "orange", "tangerine"] {
            fs::write(
                root.path().join(format!("{name}.py")),
                "raise AssertionError",
            )
            .unwrap();
        }
        let mut q = ProjectQuery::new(
            1,
            "python",
            ["-m"],
            "ochd",
            root.path().to_owned(),
            BTreeMap::new(),
        );
        q.provider = Some("python.modules".into());
        let mut cache = ProviderCache::new();
        let stop = AtomicBool::new(false);
        for (prefix, expected) in [
            ("ochd", "orchid"),
            ("tang", "tangerine"),
            ("orag", "orange"),
        ] {
            q.prefix = prefix.into();
            let (result, write) = cache.matching(&q, &stop).unwrap();
            assert!(write.is_some());
            assert!(cache.matching(&q, &stop).unwrap().1.is_none());
            assert!(
                result.candidates.iter().any(|r| r.value == expected),
                "{prefix}"
            );
            assert!(cache.get(&q).is_some());
            assert!(cache.get_project(&q).is_none());
        }
        q.prefix.clear();
        assert!(cache.matching(&q, &stop).is_none());
        assert_eq!(providers::collect_snapshot(&q, &stop).candidates.len(), 3);
        q.prefix = "or".into();
        stop.store(true, Ordering::Relaxed);
        let (result, write) = cache.matching(&q, &stop).unwrap();
        assert!(result.incomplete && write.is_none());
        assert!(cache.get(&q).is_none());
    }

    fn cargo_bin_request(root: &std::path::Path) -> SourceRequest {
        let line = "cargo run --bin ";
        SourceRequest {
            revision: 1,
            line: line.into(),
            cursor: line.len(),
            context: InputContext {
                command: "cargo".into(),
                arguments: vec!["run".into(), "--bin".into()],
                ..Default::default()
            },
            cwd: root.to_path_buf(),
            environment: Arc::new(BTreeMap::new()),
            argument_mode: crate::invocation::ArgumentMode::PowerShell,
            paths: false,
            directories_only: false,
            project: true,
            provider: Some("cargo.bins".into()),
            declaration: None,
            fuzzy: false,
        }
    }

    fn supersede_independent_fill(prefix: bool) {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        let examples = root.join("examples");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&examples).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        fs::write(src.join("main.rs"), "").unwrap();
        fs::write(examples.join("orchard.rs"), "").unwrap();
        fs::write(root.join("orchard.py"), "").unwrap();
        let (send, recv) = mpsc::channel();
        let (events, notices) = mpsc::channel();
        let mut sources = Sources::new(move |update| match update.kind {
            SourceKind::Invalidated => {
                let _ = events.send(update);
            }
            SourceKind::Project => {
                let _ = send.send(update);
            }
            _ => {}
        });
        let mut revision = 0;
        let mut query = |sources: &mut Sources, mut request: SourceRequest| {
            revision += 1;
            request.revision = revision;
            sources.submit_active(request, false);
            let update = recv.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(update.revision, revision);
            assert!(!update.incomplete);
            update
        };
        let bins = cargo_bin_request(root);
        let mut other = bins.clone();
        if prefix {
            other.context.command = "python".into();
            other.context.arguments = vec!["-m".into()];
            other.context.prefix = "orch".into();
            other.line = "python -m orch".into();
            other.provider = Some("python.modules".into());
        } else {
            other.context.arguments = vec!["run".into(), "--example".into()];
            other.line = "cargo run --example ".into();
            other.provider = Some("cargo.examples".into());
        }
        other.cursor = other.line.len();
        let cold = query(&mut sources, bins.clone());
        assert!(cold.candidates.iter().any(|c| c.label == "demo"));
        sources.set_provider_watches(cold.project_root.as_deref(), &cold.watch_paths, &[]);
        // Draining notifications does not clear their invalidation mask.
        // Warm after registration has settled so the worker consumes that
        // mask before the cache hit under test.
        drain_invalidations(&notices);
        let warm = query(&mut sources, bins.clone());
        assert!(warm.candidates.iter().any(|c| c.label == "demo"));
        sources.set_provider_watches(warm.project_root.as_deref(), &warm.watch_paths, &[]);
        assert_eq!(
            sources.lanes[0].0.lock().unwrap().watched_generation,
            Some(warm.generation)
        );
        let hit = query(&mut sources, bins.clone());
        assert!(hit.project_cache_hit);
        sources.set_provider_watches(hit.project_root.as_deref(), &hit.watch_paths, &[]);
        // Only the other request is superseded before its paths are registered.
        let pending = query(&mut sources, other.clone());
        assert!(pending.candidates.iter().any(|c| c.label == "orchard"));
        let next = query(&mut sources, bins);
        assert!(next.project_cache_hit);
        assert!(next.candidates.iter().any(|c| c.label == "demo"));
        sources.set_provider_watches(next.project_root.as_deref(), &next.watch_paths, &[]);
        // An abandoned result still has to be collected again.
        let fresh = query(&mut sources, other);
        assert!(!fresh.project_cache_hit);
        assert!(fresh.candidates.iter().any(|c| c.label == "orchard"));
    }

    #[test]
    fn replacing_a_project_fill_keeps_unrelated_watched_results() {
        supersede_independent_fill(false);
    }

    #[test]
    fn replacing_a_prefix_fill_keeps_unrelated_watched_results() {
        supersede_independent_fill(true);
    }

    #[test]
    fn target_created_before_first_registration_reaches_next_query() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let (send, recv) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind == SourceKind::Project {
                let _ = send.send(update);
            }
        });
        let cwd = root.join("work");
        fs::create_dir(&cwd).unwrap();
        let mut request = cargo_bin_request(&cwd);
        sources.submit_active(request.clone(), false);
        let cold = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(cold.watch_paths.contains(&src) && cold.candidates.is_empty());
        assert!(!sources.watch_modes.contains_key(&src));
        fs::write(src.join("main.rs"), "").unwrap();
        // A path scan can publish several updates for the same project.
        // None of them can establish coverage before the first snapshot.
        for _ in 0..2 {
            sources.set_provider_watches(cold.project_root.as_deref(), &cold.watch_paths, &[]);
        }
        assert_eq!(sources.watch_modes.get(&src), Some(&false));
        let approved =
            sources.lanes[0].0.lock().unwrap().watched_generation == Some(cold.generation);
        request.revision += 1;
        sources.submit_active(request, false);
        let next = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(next.candidates.iter().any(|c| c.label == "demo"));
        assert!(!next.project_cache_hit);
        assert!(!approved, "a later watch cannot cover the first snapshot");
    }

    fn replace_cached_result(cancel_first: bool) {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let (send, recv) = mpsc::channel();
        let (events, notices) = mpsc::channel();
        let mut sources = Sources::new(move |update| match update.kind {
            SourceKind::Invalidated => {
                let _ = events.send(update);
            }
            SourceKind::Project => {
                let _ = send.send(update);
            }
            _ => {}
        });
        let mut request = cargo_bin_request(root);
        let mut query = |sources: &mut Sources| {
            request.revision += 1;
            sources.submit_active(request.clone(), false);
            let update = recv.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(update.revision, request.revision);
            assert!(!update.incomplete);
            update
        };
        let install = |sources: &mut Sources, u: SourceUpdate| {
            sources.set_provider_watches(u.project_root.as_deref(), &u.watch_paths, &[]);
            assert_eq!(sources.watch_modes.get(&src), Some(&false));
        };
        // Consume notifications from registration before establishing a
        // known cache hit. No changes are made between the following reads.
        let cold = query(&mut sources);
        assert!(!cold.project_cache_hit);
        install(&mut sources, cold);
        drain_invalidations(&notices);
        let warmed = query(&mut sources);
        install(&mut sources, warmed);
        let hit = query(&mut sources);
        assert!(hit.project_cache_hit && hit.candidates.is_empty());
        if cancel_first {
            sources.cancel();
        }
        let next = query(&mut sources);
        assert!(next.project_cache_hit && next.candidates.is_empty());
        install(&mut sources, next);
        // A real filesystem change must still invalidate the reused result.
        fs::write(src.join("main.rs"), "").unwrap();
        wait_for_invalidated(&notices);
        let changed = query(&mut sources);
        assert!(!changed.project_cache_hit);
        assert!(changed.candidates.iter().any(|c| c.label == "demo"));
    }

    #[test]
    fn superseded_cache_hit_keeps_already_watched_snapshot() {
        replace_cached_result(false);
    }

    #[test]
    fn cancelled_cache_hit_keeps_already_watched_snapshot() {
        replace_cached_result(true);
    }

    #[test]
    fn static_result_cannot_approve_unwatched_project_entries() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let (send, recv) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind == SourceKind::Project {
                let _ = send.send(update);
            }
        });
        let mut request = cargo_bin_request(root);
        sources.submit_active(request.clone(), false);
        let update = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(update.candidates.is_empty() && update.watch_paths.contains(&src));
        let mut plain = request.clone();
        plain.revision = 2;
        plain.project = false;
        plain.provider = None;
        sources.submit_active(plain, false);
        sources.set_provider_watches(None, &[], &[]);
        assert!(!sources.watch_modes.contains_key(&src));
        fs::write(src.join("main.rs"), "").unwrap();
        request.revision = 3;
        sources.submit_active(request, false);
        let new = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!new.project_cache_hit);
        assert!(new.candidates.iter().any(|c| c.label == "demo"));
    }

    fn replace_unwatched_result(cancel_first: bool) {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let (send, recv) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind == SourceKind::Project {
                let _ = send.send(update);
            }
        });
        let mut request = cargo_bin_request(root);
        sources.submit_active(request.clone(), false);
        let first = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(first.watch_paths.contains(&src));
        assert!(!first.incomplete && first.candidates.is_empty());
        // A later revision replaces this result before the host thread installs
        // its watches. No notification is guaranteed for files below src.
        assert!(!sources.watch_modes.contains_key(&src));
        if cancel_first {
            sources.cancel();
        }
        fs::write(src.join("main.rs"), "").unwrap();
        request.revision += 1;
        sources.submit_active(request, false);
        let new = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(new.revision, 2);
        assert!(new.candidates.iter().any(|c| c.label == "demo"));
    }

    #[test]
    fn cancelled_result_before_watch_install_cannot_seed_the_next_query() {
        replace_unwatched_result(true);
    }

    #[test]
    fn superseded_result_before_watch_install_cannot_seed_the_next_query() {
        replace_unwatched_result(false);
    }

    #[test]
    fn cargo_watch_survives_static_edits_and_delivers_new_targets() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let (send, recv) = mpsc::channel();
        let (events, notices) = mpsc::channel();
        let mut sources = Sources::new(move |update| match update.kind {
            SourceKind::Invalidated => {
                let _ = events.send(update);
            }
            SourceKind::Project => {
                let _ = send.send(update);
            }
            _ => {}
        });
        let mut request = cargo_bin_request(root);
        sources.submit_active(request.clone(), false);
        let first = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!first.incomplete && first.candidates.is_empty());
        sources.set_provider_watches(first.project_root.as_deref(), &first.watch_paths, &[]);
        assert_eq!(sources.watch_modes.get(&src), Some(&false));
        let mut plain = request.clone();
        plain.project = false;
        plain.provider = None;
        for revision in 2..=3 {
            plain.revision = revision;
            sources.submit_active(plain.clone(), false);
            let before = sources.epochs[0].load(Ordering::Relaxed);
            sources.set_provider_watches(None, &[], &[]);
            assert_eq!(sources.watch_modes.get(&src), Some(&false));
            assert_eq!(sources.epochs[0].load(Ordering::Relaxed), before);
        }
        drain_invalidations(&notices);
        fs::write(src.join("main.rs"), "").unwrap();
        wait_for_invalidated(&notices);
        request.revision = 4;
        sources.submit_active(request, false);
        let new = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(new.revision, 4);
        assert!(new.candidates.iter().any(|c| c.label == "demo"));
    }

    #[test]
    fn static_edits_keep_only_a_bounded_local_workspace() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let packages = root.join("packages");
        let member = packages.join("example");
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir_all(&member).unwrap();
        let mut sources = Sources::new(|_| {});
        let mut request = cargo_bin_request(&member);
        request.context.command = "npm".into();
        request.provider = Some("npm.scripts".into());
        request.context.arguments = vec!["run".into()];
        request.line = "npm run ".into();
        request.cursor = request.line.len();
        let mut check = |paths: &[PathBuf], recursive: &[PathBuf], keep: bool| {
            request.revision += 1;
            sources.submit_active(request.clone(), false);
            sources.set_provider_watches(Some(root), paths, recursive);
            assert!(sources.watch_modes.contains_key(root));
            let mut plain = request.clone();
            plain.project = false;
            plain.provider = None;
            plain.revision += 1;
            request.revision = plain.revision;
            sources.submit_active(plain, false);
            sources.set_provider_watches(None, &[], &[]);
            assert_eq!(sources.watch_modes.contains_key(root), keep);
            assert_eq!(sources.watch_modes.contains_key(&packages), keep);
            assert_eq!(sources.watch_modes.get(&member), Some(&false));
            if !keep {
                assert_eq!(sources.watch_modes.len(), 1);
            }
        };
        check(std::slice::from_ref(&packages), &[], true);
        check(&[packages.clone(), outside.path().to_owned()], &[], false);
        check(&[], std::slice::from_ref(&packages), false);
        #[cfg(unix)]
        {
            let link = root.join("outside");
            std::os::unix::fs::symlink(outside.path(), &link).unwrap();
            check(&[packages.clone(), link], &[], false);
        }
        let many: Vec<_> = (0..40)
            .map(|i| {
                let path = packages.join(format!("member{i}"));
                fs::create_dir(&path).unwrap();
                path
            })
            .collect();
        check(&many, &[], false);
    }

    #[test]
    fn cargo_watches_do_not_reuse_snapshots_from_before_a_gap() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let (send, recv) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind == SourceKind::Project {
                let _ = send.send(update);
            }
        });
        let mut request = cargo_bin_request(root);
        sources.submit_active(request.clone(), false);
        let first = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!first.incomplete && first.candidates.is_empty());
        sources.set_provider_watches(first.project_root.as_deref(), &first.watch_paths, &[]);
        assert!(sources.watch_modes.contains_key(&src));

        // Simulate an explicit loss of provider coverage without changing cwd.
        sources.set_provider_watches(None, &[], &[]);
        assert!(!sources.watch_modes.contains_key(&src));
        assert!(sources.watch_modes.contains_key(root));
        fs::write(src.join("main.rs"), "").unwrap();
        request.revision += 1;
        sources.submit_active(request.clone(), false);
        let second = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(second.revision, 2);
        assert!(second.candidates.iter().any(|c| c.label == "demo"));

        sources.set_provider_watches(second.project_root.as_deref(), &second.watch_paths, &[]);
        let away = tempfile::tempdir().unwrap();
        let mut other = request.clone();
        other.cwd = away.path().to_path_buf();
        other.revision += 1;
        other.project = false;
        sources.submit_active(other, false);
        assert!(!sources.watch_modes.contains_key(root));
        fs::remove_file(src.join("main.rs")).unwrap();
        request.revision += 2;
        sources.submit_active(request, false);
        let last = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(last.revision, 4);
        assert!(!last.incomplete && last.candidates.is_empty());
    }

    #[test]
    fn cargo_watch_follows_created_and_recreated_bin_directory() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let src = root.join("src");
        let bin = src.join("bin");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let query = ProjectQuery::new(
            1,
            "cargo",
            ["run", "--bin"],
            "",
            root.to_path_buf(),
            BTreeMap::new(),
        );
        let (send, receiver) = mpsc::channel();
        let mut sources = Sources::new(move |update| {
            if update.kind == SourceKind::Invalidated {
                let _ = send.send(update);
            }
        });
        let mut refresh = |expected: &[&str]| {
            let result = providers::collect_snapshot(&query, &AtomicBool::new(false));
            assert!(!result.incomplete);
            let names: Vec<_> = result.candidates.iter().map(|c| c.value.as_str()).collect();
            assert_eq!(names, expected);
            sources.set_provider_watches(
                result.project_root.as_deref(),
                &result.watch_paths,
                &result.recursive_watch_paths,
            );
        };
        refresh(&[]);
        fs::create_dir(&bin).unwrap();
        fs::write(bin.join("first.rs"), "").unwrap();
        wait_for_invalidated(&receiver);
        refresh(&["first"]);
        drain_invalidations(&receiver);

        fs::remove_file(bin.join("first.rs")).unwrap();
        fs::remove_dir(&bin).unwrap();
        wait_for_invalidated(&receiver);
        refresh(&[]);
        drain_invalidations(&receiver);

        fs::create_dir(&bin).unwrap();
        fs::write(bin.join("second.rs"), "").unwrap();
        wait_for_invalidated(&receiver);
        refresh(&["second"]);
    }

    #[test]
    fn edit_revisions_keep_the_same_watch_registrations() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let mut sources = Sources::new(|_| {});
        let mut request = SourceRequest {
            revision: 1,
            line: "git".into(),
            cursor: 3,
            context: InputContext::default(),
            cwd: project.clone(),
            environment: Arc::new(BTreeMap::new()),
            argument_mode: crate::invocation::ArgumentMode::PowerShell,
            paths: false,
            directories_only: false,
            project: false,
            declaration: None,
            provider: None,
            fuzzy: false,
        };
        sources.submit(request.clone(), false);
        sources.set_provider_watches(Some(&project), std::slice::from_ref(&project), &[]);
        let before = sources.watch_modes.clone();
        request.revision = 2;
        request.line = "git s".into();
        request.cursor = request.line.len();
        sources.submit(request, false);
        assert_eq!(sources.watch_modes, before);
    }
}
