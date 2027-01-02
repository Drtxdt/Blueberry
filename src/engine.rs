//! Command discovery and deterministic completion for the native host.
//!
//! Discovery is deliberately separate from completion. A [`Discovery`] owns
//! the directory iterators and advances them in small, bounded batches, while
//! [`CommandIndex`] is a cheap immutable snapshot that can be queried at any
//! point. This means a large PATH never blocks the first completion query and
//! a partially built index is still useful to the caller.

use crate::model::{Candidate, CandidateKind, Completion, InputContext, ShellCommand};
use crate::specs;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions, ReadDir};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CACHE_VERSION: u32 = 2;
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";
pub(crate) const MAX_RESULTS: usize = 1_000;
const DISCOVERY_BATCH_ENTRIES: usize = 256;
const DISCOVERY_BATCH_BUDGET: Duration = Duration::from_millis(4);
const MAX_ALIAS_DEPTH: usize = 8;
const MAX_SYMLINK_DEPTH: usize = 64;

/// An ordered command index. Entries are kept in discovery order, so the
/// first matching PATH entry wins both indexing and display order.
#[derive(Clone)]
pub struct CommandIndex {
    entries: Vec<IndexedCommand>,
    by_name: HashMap<String, usize>,
    context: CacheContext,
    context_valid: bool,
    complete: bool,
    /// Commands discovered from PATH. Keeping this baseline lets a session
    /// alias shadow an application temporarily and restores the application
    /// when the next complete session snapshot no longer contains that alias.
    base_entries: Vec<IndexedCommand>,
    session_commands: HashMap<String, IndexedCommand>,
    session_order: Vec<String>,
    system_commands: Vec<IndexedCommand>,
    // Only finished, error-free directories, before PATH shadowing or session overlays.
    directory_cache: Vec<std::sync::Arc<DirectoryRecord>>,
}

impl Default for CommandIndex {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            by_name: HashMap::new(),
            context: CacheContext::default(),
            context_valid: false,
            complete: true,
            base_entries: Vec::new(),
            session_commands: HashMap::new(),
            session_order: Vec::new(),
            system_commands: Vec::new(),
            directory_cache: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct IndexedCommand {
    name: String,
    kind: CandidateKind,
    #[serde(default)]
    description: String,
    #[serde(default)]
    definition: String,
    #[serde(default)]
    executable_path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct CacheContext {
    path: String,
    pathext: String,
    #[serde(default)]
    directories: Vec<DirectoryStamp>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct DirectoryStamp {
    path: String,
    /// Directory modification time in nanoseconds since the Unix epoch.
    /// `None` is also used for a missing directory and for a deliberately
    /// skipped remote PATH entry.
    modified: Option<u128>,
    /// A failed metadata access is distinct from an empty directory. It is
    /// retained in the context so a future cache validation cannot silently
    /// turn an access failure into a successful scan.
    #[serde(default = "default_accessible")]
    accessible: bool,
    /// An absolute Windows path whose parent and leaf both rejected metadata
    /// and enumeration. Keep the raw PATH and this decision in the cache key.
    #[serde(default)]
    denied_tree: bool,
}

impl DirectoryStamp {
    fn exclusion_message(&self) -> String {
        format!(
            "{}: 当前账户无权列出此 PATH 目录及其父目录，已跳过",
            self.path
        )
    }
}

fn default_accessible() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheFile<Commands = Vec<IndexedCommand>> {
    version: u32,
    context: CacheContext,
    /// Only complete snapshots are persisted. The field is intentionally
    /// required for v2 files so a hand-written or truncated cache is rejected.
    complete: bool,
    commands: Commands,
}

#[derive(Debug, Serialize, Deserialize)]
struct DirectoryRecord {
    stamp: DirectoryStamp,
    files: Vec<String>,
}

#[derive(Deserialize)]
struct DirectoryCache {
    version: u32,
    pathext: String,
    directories: Vec<DirectoryRecord>,
}

/// A resumable PATH discovery operation.
///
/// [`step`](Self::step) processes at most roughly 256 directory entries or
/// four milliseconds of work, whichever comes first. It never sleeps: the
/// host worker can wait on its condition variable between calls and can
/// cancel the scan at a batch boundary.
pub struct Discovery {
    index: CommandIndex,
    directories: Vec<PathBuf>,
    extensions: Vec<String>,
    directory_index: usize,
    current: Option<DirectoryScan>,
    reuse: HashMap<String, DirectoryRecord>,
    reused: usize,
    access_error: bool,
    diagnostics: Vec<String>,
    done: bool,
}

struct DirectoryScan {
    read_dir: ReadDir,
    found: Vec<FoundCommand>,
    cacheable: bool,
}

struct FoundCommand {
    extension_rank: usize,
    lower_name: String,
    stem: String,
    executable_path: PathBuf,
}

enum EntryInspection {
    Candidate(FoundCommand),
    Ignore,
    AccessError,
}

enum DirectoryStart {
    Opened,
    Skipped,
    Finished,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LinkStatus {
    Local,
    Remote,
    Dangling,
    Inaccessible,
}

impl Discovery {
    /// Start discovery from an explicit PATH/PATHEXT snapshot.
    pub fn new(path: &OsStr, pathext: &OsStr) -> Self {
        // The cache context is deliberately captured before opening any
        // directory. A directory can change while a long scan is running;
        // using the pre-scan stamps makes that race invalidate the cache on
        // the next launch instead of recording a misleading post-scan state.
        let context = context_for_env(path, pathext);
        let directories = split_path(path);
        let extensions = parse_pathext(pathext);
        let index = CommandIndex {
            entries: Vec::new(),
            by_name: HashMap::new(),
            context,
            context_valid: true,
            complete: false,
            base_entries: Vec::new(),
            session_commands: HashMap::new(),
            session_order: Vec::new(),
            system_commands: Vec::new(),
            directory_cache: Vec::new(),
        };
        Self {
            index,
            directories,
            extensions,
            directory_index: 0,
            current: None,
            reuse: HashMap::new(),
            reused: 0,
            access_error: false,
            diagnostics: Vec::new(),
            done: false,
        }
    }

    /// Seed only names and executable paths. A directory timestamp does not
    /// capture chmod or a retargeted symlink, so the scan always continues.
    #[cfg(unix)]
    pub(crate) fn unix_seed(&self, path: &Path) -> Option<CommandIndex> {
        if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024) {
            return None;
        }
        let cache: CacheFile = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        if cache.version != CACHE_VERSION || !cache.complete || cache.context != self.index.context
        {
            return None;
        }
        let mut seed = CommandIndex {
            complete: false,
            ..CommandIndex::default()
        };
        let roots: HashSet<_> = self.directories.iter().map(PathBuf::as_path).collect();
        for cmd in cache.commands {
            let file = cmd.executable_path?;
            if !file.is_absolute()
                || file.file_name()? != OsStr::new(&cmd.name)
                || !roots.contains(file.parent()?)
                || cmd.name.chars().any(char::is_control)
            {
                return None;
            }
            seed.insert_executable(cmd.name, file);
        }
        Some(seed)
    }

    pub(crate) fn reuse_directories(&mut self, path: &Path) {
        // Never trust a directory record as a complete PATH snapshot.
        let path = path.with_extension("directories.json");
        if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024) {
            return;
        }
        let Some(saved) = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<DirectoryCache>(&bytes).ok())
        else {
            return;
        };
        if saved.version != CACHE_VERSION || saved.pathext != self.index.context.pathext {
            return;
        }
        self.reuse = saved
            .directories
            .into_iter()
            .map(|d| (d.stamp.path.clone(), d))
            .collect();
    }

    pub(crate) fn discovered_count(&self) -> usize {
        self.index.entries.len()
    }

    pub(crate) fn reused_directories(&self) -> usize {
        self.reused
    }

    /// Advance discovery by one bounded batch. Returns `true` after every
    /// PATH directory has been examined. An access error still ends the scan,
    /// but the resulting snapshot remains incomplete and cannot be cached.
    pub fn step(&mut self) -> bool {
        if self.done {
            return true;
        }

        let started = Instant::now();
        let mut processed = 0usize;
        loop {
            if processed >= DISCOVERY_BATCH_ENTRIES
                || (processed > 0 && started.elapsed() >= DISCOVERY_BATCH_BUDGET)
            {
                break;
            }

            if self.current.is_none() {
                match self.begin_next_directory() {
                    DirectoryStart::Opened => {}
                    DirectoryStart::Skipped => {
                        // A missing, remote, or inaccessible PATH entry is
                        // still a directory boundary. Counting it prevents a
                        // long run of skipped entries from escaping the
                        // batch budget.
                        processed += 1;
                        continue;
                    }
                    DirectoryStart::Finished => break,
                }
            }

            let Some(scan) = self.current.as_mut() else {
                break;
            };
            match scan.read_dir.next() {
                Some(Ok(entry)) => {
                    processed += 1;
                    match inspect_executable(&entry, &self.extensions) {
                        EntryInspection::Candidate(candidate) => scan.found.push(candidate),
                        EntryInspection::Ignore => {}
                        EntryInspection::AccessError => {
                            scan.cacheable = false;
                            self.access_error = true;
                            if self.diagnostics.len() < 32 {
                                self.diagnostics.push(format!(
                                    "{}: executable metadata access failed",
                                    entry.path().display()
                                ));
                            }
                        }
                    }
                }
                Some(Err(error)) => {
                    processed += 1;
                    scan.cacheable = false;
                    // A broken target is handled by inspect_executable. An
                    // iterator error means the directory could not be fully
                    // enumerated and therefore must make the snapshot
                    // incomplete.
                    self.access_error = true;
                    if self.diagnostics.len() < 32 {
                        self.diagnostics.push(format!(
                            "{}: {error}",
                            self.directories[self.directory_index - 1].display()
                        ));
                    }
                }
                None => {
                    // EOF is the boundary at which the directory's sorted
                    // candidates become part of the snapshot. Count that
                    // boundary as work as well as ordinary entries.
                    processed += 1;
                    self.finish_current_directory();
                }
            }
        }

        if self.current.is_none() && self.directory_index >= self.directories.len() {
            self.done = true;
            self.index.complete = !self.access_error;
        }
        self.done
    }

    /// Return a queryable snapshot of all entries found so far.
    pub fn snapshot(&self) -> CommandIndex {
        Self::prepare_snapshot(self.index.clone())
    }

    /// Transfer a scan's last snapshot without copying the whole lookup table.
    pub(crate) fn into_index(self) -> CommandIndex {
        Self::prepare_snapshot(self.index)
    }

    fn prepare_snapshot(mut snapshot: CommandIndex) -> CommandIndex {
        // Discovery has no session overlay. Keeping the baseline synchronized
        // is what lets the host call replace_shell_commands on every batch.
        snapshot.base_entries = snapshot.entries.clone();
        snapshot.session_commands.clear();
        snapshot.session_order.clear();
        snapshot
    }

    /// Whether the scan has ended and every searchable directory was enumerated without
    /// an access error.
    pub fn is_complete(&self) -> bool {
        self.done && !self.access_error
    }

    /// Bounded failure details for the existing diagnostic status file.
    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    fn begin_next_directory(&mut self) -> DirectoryStart {
        let Some(directory) = self.directories.get(self.directory_index).cloned() else {
            self.done = true;
            self.index.complete = !self.access_error;
            return DirectoryStart::Finished;
        };
        self.directory_index += 1;

        let stamp = &self.index.context.directories[self.directory_index - 1];
        if stamp.denied_tree {
            if directory_stamp(&directory) == *stamp {
                if self.diagnostics.len() < 32 {
                    self.diagnostics.push(stamp.exclusion_message());
                }
                return DirectoryStart::Skipped;
            }
            // An access transition during a scan must never publish a hit.
            self.access_error = true;
            if self.diagnostics.len() < 32 {
                self.diagnostics.push(format!(
                    "{}: PATH permissions changed during scan",
                    directory.display()
                ));
            }
        }
        // A local PATH symlink is fine, but a symlink chain ending at a
        // UNC/remote target is intentionally ignored before read_dir can
        // block on the remote server.
        match symlink_target_status(&directory) {
            LinkStatus::Remote => return DirectoryStart::Skipped,
            LinkStatus::Inaccessible => {
                self.access_error = true;
                if self.diagnostics.len() < 32 {
                    self.diagnostics.push(format!(
                        "{}: PATH target access failed",
                        directory.display()
                    ));
                }
                return DirectoryStart::Skipped;
            }
            LinkStatus::Local | LinkStatus::Dangling => {}
        }

        match fs::read_dir(&directory) {
            Ok(read_dir) => {
                let cacheable = directory.is_absolute()
                    && stamp.accessible
                    && stamp.modified.is_some()
                    && !self.extensions.is_empty()
                    && directory.to_str().is_some();
                // Opening the directory first detects revoked permissions even if
                // the last-write stamp did not change. Rebuild paths from basenames.
                if cacheable
                    && let Some(record) = self.reuse.remove(&stamp.path)
                    && record.stamp == *stamp
                    && record.files.iter().all(|file| {
                        Path::new(file).file_name() == Some(OsStr::new(file))
                            && !file.contains(['/', '\\', ':', '\0'])
                            && executable_stem(file, &self.extensions).is_some()
                    })
                {
                    for file in &record.files {
                        let (name, _) = executable_stem(file, &self.extensions).unwrap();
                        self.index.insert_executable(name, directory.join(file));
                    }
                    self.index.directory_cache.push(std::sync::Arc::new(record));
                    self.reused += 1;
                    return DirectoryStart::Skipped;
                }
                self.current = Some(DirectoryScan {
                    read_dir,
                    found: Vec::new(),
                    cacheable,
                });
                DirectoryStart::Opened
            }
            Err(error) => {
                // A missing PATH component is ordinary and is treated as
                // examined. Permission and other enumeration failures are
                // recorded so the result cannot be mistaken for a full
                // scan and cached.
                if is_scan_access_error(&error) {
                    self.access_error = true;
                    if self.diagnostics.len() < 32 {
                        self.diagnostics
                            .push(format!("{}: {error}", directory.display()));
                    }
                }
                DirectoryStart::Skipped
            }
        }
    }

    fn finish_current_directory(&mut self) {
        let Some(mut scan) = self.current.take() else {
            return;
        };
        scan.found.sort_by(|left, right| {
            left.extension_rank
                .cmp(&right.extension_rank)
                .then_with(|| left.lower_name.cmp(&right.lower_name))
                .then_with(|| {
                    left.stem
                        .to_ascii_lowercase()
                        .cmp(&right.stem.to_ascii_lowercase())
                })
        });
        if scan.cacheable {
            let files = scan
                .found
                .iter()
                .map(|cmd| cmd.executable_path.file_name()?.to_str().map(String::from))
                .collect::<Option<Vec<_>>>();
            if let Some(files) = files {
                self.index
                    .directory_cache
                    .push(std::sync::Arc::new(DirectoryRecord {
                        stamp: self.index.context.directories[self.directory_index - 1].clone(),
                        files,
                    }));
            }
        }
        for found in scan.found {
            self.index
                .insert_executable(found.stem, found.executable_path);
        }
    }
}

impl CommandIndex {
    /// Discover executable commands using the process PATH and PATHEXT.
    pub fn discover() -> Self {
        #[cfg(unix)]
        if env::var_os("PATHEXT").is_none() {
            return Self::discover_with_env(
                &env::var_os("PATH").unwrap_or_default(),
                OsStr::new(""),
            );
        }
        let path = env::var_os("PATH").unwrap_or_default();
        let pathext =
            env::var_os("PATHEXT").unwrap_or_else(|| OsStr::new(DEFAULT_PATHEXT).to_os_string());
        Self::discover_with_env(&path, &pathext)
    }

    /// Discover commands with an explicit environment snapshot. The scan is
    /// advanced to completion for this synchronous convenience API; callers
    /// that need incremental work should use [`Discovery`] directly.
    pub fn discover_with_env(path: &OsStr, pathext: &OsStr) -> Self {
        let mut discovery = Discovery::new(path, pathext);
        while !discovery.step() {}
        discovery.into_index()
    }

    /// Load a cache only when it was written for the current PATH/PATHEXT.
    pub fn load(path: &Path) -> Result<Self> {
        let context = current_context();
        Self::load_with_context(path, context)
    }

    /// Load a cache against an explicit PATH/PATHEXT snapshot.
    pub fn load_with_env(path: &Path, path_env: &OsStr, pathext: &OsStr) -> Result<Self> {
        Self::load_with_context(path, context_for_env(path_env, pathext))
    }

    fn load_with_context(path: &Path, context: CacheContext) -> Result<Self> {
        let bytes =
            fs::read(path).with_context(|| format!("read command cache {}", path.display()))?;
        let cache: CacheFile = serde_json::from_slice(&bytes)
            .with_context(|| format!("parse command cache {}", path.display()))?;
        if cache.version != CACHE_VERSION {
            bail!("unsupported command cache version {}", cache.version);
        }
        if !cache.complete {
            bail!("command cache contains an incomplete discovery");
        }
        if cache.context != context {
            bail!("command cache PATH/PATHEXT context is stale");
        }
        // Older writers expanded explicit empty PATHEXT to the defaults.
        if parse_pathext(OsStr::new(&cache.context.pathext)).is_empty()
            && !cache.commands.is_empty()
        {
            bail!("command cache contains executables for an empty PATHEXT");
        }

        let mut index = Self {
            entries: Vec::new(),
            by_name: HashMap::new(),
            context: cache.context,
            context_valid: true,
            complete: true,
            base_entries: Vec::new(),
            session_commands: HashMap::new(),
            session_order: Vec::new(),
            system_commands: Vec::new(),
            directory_cache: Vec::new(),
        };
        for command in cache.commands {
            index.insert_command(command, false);
        }
        index.base_entries = index.entries.clone();
        Ok(index)
    }

    fn insert_executable(&mut self, name: String, executable_path: PathBuf) {
        self.insert_command(
            IndexedCommand {
                name,
                kind: CandidateKind::Command,
                description: String::new(),
                definition: String::new(),
                executable_path: Some(executable_path),
            },
            false,
        );
    }

    #[cfg(unix)]
    pub(crate) fn same_executables(&self, other: &Self) -> bool {
        self.entries
            .iter()
            .map(|c| &c.executable_path)
            .eq(other.entries.iter().map(|c| &c.executable_path))
    }

    pub(crate) fn has_directory_cache(&self) -> bool {
        !self.directory_cache.is_empty()
    }

    pub(crate) fn save_directories(
        &self,
        path: &Path,
        publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<()> {
        #[derive(Serialize)]
        struct Records<'a> {
            version: u32,
            pathext: &'a str,
            directories: Vec<&'a DirectoryRecord>,
        }
        let data = serde_json::to_vec(&Records {
            version: CACHE_VERSION,
            pathext: &self.context.pathext,
            directories: self.directory_cache.iter().map(|d| d.as_ref()).collect(),
        })?;
        Self::publish_bytes(&path.with_extension("directories.json"), &data, publish)
    }

    /// Save an index as a complete file and atomically publish it.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.save_with_publish(path, replace_file)
    }

    pub(crate) fn save_with_publish(
        &self,
        path: &Path,
        publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<()> {
        if !self.is_complete() {
            bail!("cannot persist an incomplete command discovery");
        }
        let cache = CacheFile {
            version: CACHE_VERSION,
            context: if self.context_valid {
                self.context.clone()
            } else {
                current_context()
            },
            complete: true,
            // Session aliases/functions/cmdlets are supplied by the current
            // PowerShell process and must not become persistent cache data.
            commands: &self.base_entries,
        };
        let bytes = serde_json::to_vec(&cache).context("serialize command cache")?;
        Self::publish_bytes(path, &bytes, publish)
    }

    fn publish_bytes(
        path: &Path,
        bytes: &[u8],
        publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<()> {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create command cache directory {}", parent.display()))?;
        }

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let file_name = path
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("commands");
        let temporary = parent.join(format!(
            ".{file_name}.tmp-{}-{stamp}-{counter}",
            std::process::id()
        ));

        let write_result = (|| -> io::Result<()> {
            let mut options = OpenOptions::new();
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.write(true).create_new(true).open(&temporary)?;
            file.write_all(bytes)?;
            file.flush()?;
            file.sync_all()?;
            drop(file);
            publish(&temporary, path)
        })();

        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| format!("write command cache {}", path.display()));
        }
        Ok(())
    }

    pub fn argument_mode(
        &self,
        command: &str,
        environment: &BTreeMap<String, String>,
        cwd: &Path,
    ) -> crate::invocation::ArgumentMode {
        let mut name = command.to_owned();
        for _ in 0..MAX_ALIAS_DEPTH {
            let entry = self
                .by_name
                .get(&command_key(&name))
                .and_then(|index| self.entries.get(*index));
            let Some(entry) = entry else {
                return if Path::new(&name).components().count() > 1 {
                    crate::invocation::shell_mode(&name, environment, &[], cwd)
                } else {
                    crate::invocation::ArgumentMode::PowerShell
                };
            };
            if entry.kind == CandidateKind::Alias {
                name.clone_from(&entry.definition);
                continue;
            }
            return entry.executable_path.as_ref().map_or(
                crate::invocation::ArgumentMode::PowerShell,
                |path| {
                    crate::invocation::shell_mode(&path.to_string_lossy(), environment, &[], cwd)
                },
            );
        }
        crate::invocation::ArgumentMode::PowerShell
    }

    /// Merge commands reported by the actual PowerShell session.
    pub fn merge_shell_commands(&mut self, commands: Vec<ShellCommand>) {
        for command in commands {
            self.merge_session_command(command);
        }
        self.rebuild_entries();
    }

    /// Replace the session command snapshot and restore PATH commands that
    /// were previously shadowed by aliases/functions/cmdlets.
    pub fn replace_shell_commands(&mut self, commands: Vec<ShellCommand>) {
        self.session_commands.clear();
        self.session_order.clear();
        for command in commands {
            self.merge_session_command(command);
        }
        self.rebuild_entries();
    }

    // Publish both overlays in one rebuild, preserving runspace precedence.
    pub(crate) fn replace_overlays(&mut self, system: &[ShellCommand], shell: &[ShellCommand]) {
        if system.is_empty()
            && shell.is_empty()
            && self.system_commands.is_empty()
            && self.session_commands.is_empty()
        {
            return;
        }
        let mut declarations = Self::default();
        declarations.merge_shell_commands(system.to_vec());
        self.system_commands = declarations.entries;
        self.replace_shell_commands(shell.to_vec());
    }

    /// Available module declarations are separate from actual runspace definitions.
    pub fn replace_system_commands(&mut self, commands: Vec<ShellCommand>) {
        let mut declarations = Self::default();
        declarations.replace_shell_commands(commands);
        self.system_commands = declarations.entries;
        self.rebuild_entries();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn excluded_directories(&self) -> impl Iterator<Item = String> + '_ {
        self.context
            .directories
            .iter()
            .filter(|s| s.denied_tree)
            .map(DirectoryStamp::exclusion_message)
    }

    /// Whether this snapshot represents a complete scan of searchable PATH entries. A complete
    /// empty index is valid; it is distinct from a scan still in progress.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Complete a line at a UTF-8 byte cursor. The returned replacement range
    /// always spans the complete current token, including its suffix after the
    /// cursor, when a cursor is placed in the middle of a token.
    pub fn complete(&self, line: &str, cursor: usize, cwd: &Path, limit: usize) -> Completion {
        self.complete_with_descriptions(line, cursor, cwd, limit, &BTreeMap::new())
    }

    /// Complete with optional localized descriptions. The map is keyed by the
    /// declarative spec candidate key; command descriptions use a normalized
    /// canonical command key.
    pub fn complete_with_descriptions(
        &self,
        line: &str,
        cursor: usize,
        cwd: &Path,
        limit: usize,
        overrides: &BTreeMap<String, String>,
    ) -> Completion {
        self.complete_configured(line, cursor, cwd, limit, overrides, None, false, true, None)
    }

    pub fn input_context(&self, line: &str, cursor: usize) -> InputContext {
        let cursor = clamp_cursor(line, cursor);
        let tokens = lex_line(line);
        let current = current_token(line, &tokens, cursor);
        let start = segment_start(&tokens, current.start);
        let command = tokens
            .iter()
            .find(|token| !token.separator && token.start >= start && token.start <= current.start);
        let command_position = command.is_none_or(|command| command.start == current.start);
        let redirect = tokens
            .iter()
            .rev()
            .find(|t| t.separator && t.end <= current.start)
            .is_some_and(|t| t.raw == ">");
        InputContext {
            command: if redirect {
                "__shell_redirection".into()
            } else {
                command
                    .map(|c| self.resolve_command(&decode_power_shell(&c.raw)))
                    .unwrap_or_default()
            },
            arguments: preceding_arguments(&tokens, start, current.start),
            prefix: TokenContext::from(line, &current, cursor).value_before,
            replace_start: current.start,
            replace_end: current.end,
            command_position: command_position && !redirect,
            suppressed: comment_at_cursor(line, cursor),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_configured(
        &self,
        line: &str,
        cursor: usize,
        cwd: &Path,
        limit: usize,
        overrides: &BTreeMap<String, String>,
        context: Option<&InputContext>,
        fuzzy: bool,
        paths: bool,
        catalog: Option<&crate::spec_catalog::Catalog>,
    ) -> Completion {
        let cursor = clamp_cursor(line, cursor);
        let context = blueberry_parser::nested(
            context
                .cloned()
                .unwrap_or_else(|| self.input_context(line, cursor)),
        );
        let catalog_ref = catalog.unwrap_or_else(|| crate::spec_catalog::Catalog::builtin());
        let spec = self.resolve_spec(&context, catalog_ref, fuzzy, blueberry_cli::Shell::Pwsh);
        self.complete_resolved(
            line, cursor, cwd, limit, overrides, &context, fuzzy, paths, catalog, spec, None,
        )
    }

    pub(crate) fn resolve_spec(
        &self,
        context: &InputContext,
        catalog: &crate::spec_catalog::Catalog,
        fuzzy: bool,
        shell: blueberry_cli::Shell,
    ) -> Option<crate::specs::SpecResult> {
        if context.command_position || context.suppressed {
            return None;
        }
        let command = self.resolve_command(&context.command);
        let spec = if fuzzy {
            catalog.lookup_unfiltered(&command, &context.arguments, &context.prefix)
        } else {
            catalog.lookup(&command, &context.arguments, &context.prefix)
        };
        if shell.powershell() && command.contains('-') && !context.prefix.starts_with("--") {
            let kind = self
                .session_commands
                .get(&command_key(&command))
                .map(|c| c.kind);
            crate::powershell_parameters::extend(
                shell, &command, kind, context, catalog, spec, fuzzy,
            )
        } else {
            spec
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn complete_resolved(
        &self,
        line: &str,
        cursor: usize,
        cwd: &Path,
        limit: usize,
        overrides: &BTreeMap<String, String>,
        context: &InputContext,
        fuzzy: bool,
        paths: bool,
        catalog: Option<&crate::spec_catalog::Catalog>,
        spec_result: Option<crate::specs::SpecResult>,
        usage: Option<&crate::ranking::UsageSnapshot>,
    ) -> Completion {
        if context.replace_start > cursor
            || context.replace_end < cursor
            || line
                .get(context.replace_start..context.replace_end)
                .is_none()
        {
            return Completion::default();
        }
        let current = Token {
            start: context.replace_start,
            end: context.replace_end,
            raw: line[context.replace_start..context.replace_end].into(),
            separator: false,
        };
        let mut replacement = Completion {
            replace_start: current.start,
            replace_end: current.end,
            candidates: Vec::new(),
            incomplete: !self.complete,
            argument_hint: String::new(),
            pending: false,
            error: None,
        };
        let effective_limit = limit.min(MAX_RESULTS);
        if effective_limit == 0 || context.suppressed {
            return replacement;
        }

        let token_context = TokenContext::from(line, &current, cursor);
        let prefix = context.prefix.clone();

        if context.command_position {
            let mut candidates = self.command_candidates(
                &prefix,
                &token_context,
                if limit == usize::MAX {
                    limit
                } else {
                    effective_limit
                },
                overrides,
                fuzzy,
                (usage, cwd),
            );
            if let Some(catalog) = catalog {
                for candidate in &mut candidates {
                    let (resolved, targets) =
                        self.resolve_command_with_alias_targets(&candidate.label);
                    let canonical = catalog
                        .canonical_command(&resolved)
                        .unwrap_or_else(|| resolved.clone());
                    if override_value(overrides, &candidate.label).is_none()
                        && override_value(overrides, &resolved).is_none()
                        && override_value(overrides, &canonical).is_none()
                        && targets
                            .iter()
                            .all(|target| override_value(overrides, target).is_none())
                        && let Some(description) = catalog.describe_command(&resolved)
                    {
                        candidate.description = description.into();
                        if let Some(node) = catalog.nodes.get(&canonical) {
                            candidate.description_source = node.source.clone();
                            candidate.detail = format!(
                                "{}\n{}\n示例：\n{}",
                                candidate.detail,
                                node.detail,
                                node.examples.join("\n")
                            );
                        }
                    }
                }
            }
            return Completion {
                candidates,
                ..replacement
            };
        }

        let mut candidates = Vec::new();
        let mut path_values = false;
        let mut no_spec = true;

        if let Some(result) = spec_result {
            replacement.argument_hint = result.argument_hint.clone();
            no_spec = false;
            path_values = result.path_values || result.options_ended;
            let mut seen = HashSet::new();
            for candidate in result.candidates {
                if !seen.insert(candidate.key.clone()) {
                    continue;
                }
                let (description, source) = match override_value(overrides, &candidate.key) {
                    Some(text) => (text, "user"),
                    None => (candidate.description, ""),
                };
                let insert_text = format_insert(&candidate.name, &token_context, false);
                candidates.push(Candidate {
                    label: candidate.name,
                    insert_text,
                    description,
                    description_source: source.into(),
                    kind: candidate.kind,
                    id: candidate.key,
                    source: candidate.source,
                    detail: candidate.detail,
                    append_space: candidate.append_space,
                    ..Default::default()
                });
            }
        }

        // Specs explicitly opt into path values. Unknown commands retain the
        // useful local filesystem fallback used by the original engine, while
        // options are never treated as paths.
        if paths && candidates.is_empty() && !prefix.starts_with('-') && (path_values || no_spec) {
            candidates = filesystem_candidates(cwd, &prefix, &token_context, effective_limit);
            if matches!(
                self.resolve_command(&context.command)
                    .to_ascii_lowercase()
                    .as_str(),
                "cd" | "set-location" | "push-location" | "pushd"
            ) {
                candidates.retain(|c| c.kind == CandidateKind::Directory);
            }
        }
        if limit != usize::MAX
            && !candidates
                .iter()
                .any(|c| matches!(c.kind, CandidateKind::File | CandidateKind::Directory))
        {
            crate::ranking::sort(&mut candidates, &prefix, fuzzy, None, cwd, effective_limit);
        }

        Completion {
            candidates,
            ..replacement
        }
    }

    fn insert_command(&mut self, command: IndexedCommand, replace: bool) {
        let mut command = command;
        command.name = command.name.trim().to_owned();
        let key = command_key(&command.name);
        if key.is_empty() {
            return;
        }
        if let Some(&index) = self.by_name.get(&key) {
            if replace
                && command_priority(&command.kind) >= command_priority(&self.entries[index].kind)
            {
                self.entries[index] = command;
            }
            return;
        }
        let index = self.entries.len();
        self.entries.push(command);
        self.by_name.insert(key, index);
    }

    fn merge_session_command(&mut self, command: ShellCommand) {
        let name = command.name.trim();
        if name.is_empty() {
            return;
        }
        let command_kind = shell_kind(&command.kind);
        let executable_path = if command_kind == CandidateKind::Command {
            definition_path(&command.definition)
        } else {
            None
        };
        let indexed = IndexedCommand {
            name: name.to_owned(),
            kind: command_kind,
            // Descriptions are resolved at query time from the canonical
            // command/spec. The definition remains solely for alias target
            // resolution and is never presented as a guessed description.
            description: String::new(),
            definition: command.definition,
            executable_path,
        };
        let key = command_key(name);
        if let Some(existing) = self.session_commands.get(&key) {
            if command_priority(&indexed.kind) < command_priority(&existing.kind) {
                return;
            }
        } else {
            self.session_order.push(key.clone());
        }
        self.session_commands.insert(key, indexed);
    }

    fn rebuild_entries(&mut self) {
        self.entries = self.base_entries.clone();
        self.by_name.clear();
        for index in 0..self.entries.len() {
            self.by_name
                .insert(command_key(&self.entries[index].name), index);
        }
        for command in &self.system_commands {
            let key = command_key(&command.name);
            if let Some(&index) = self.by_name.get(&key) {
                self.entries[index] = command.clone();
            } else {
                self.by_name.insert(key, self.entries.len());
                self.entries.push(command.clone());
            }
        }
        for key in &self.session_order {
            let Some(command) = self.session_commands.get(key).cloned() else {
                continue;
            };
            if let Some(&index) = self.by_name.get(key) {
                // Keep a real PATH executable addressable by its filename
                // when a session alias takes its bare name. No filesystem
                // probes or speculative executable names on the typing path.
                if command.kind == CandidateKind::Alias
                    && let Some(native) = self.base_entries.get(index)
                    && let Some(file) = native.executable_path.as_deref()
                    && let Some((name, filename)) = file
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(|s| (s, command_key(s)))
                    && without_program_extension(&filename) == Some(key.as_str())
                    && !self.by_name.contains_key(&filename)
                    && !self.session_commands.contains_key(&filename)
                {
                    let mut explicit = native.clone();
                    explicit.name = name.to_owned();
                    self.by_name.insert(filename, self.entries.len());
                    self.entries.push(explicit);
                }
                self.entries[index] = command;
            } else {
                let index = self.entries.len();
                self.entries.push(command);
                self.by_name.insert(key.clone(), index);
            }
        }
    }

    fn command_candidates(
        &self,
        prefix: &str,
        context: &TokenContext,
        limit: usize,
        overrides: &BTreeMap<String, String>,
        fuzzy: bool,
        learning: (Option<&crate::ranking::UsageSnapshot>, &Path),
    ) -> Vec<Candidate> {
        // insert_command and rebuild_entries maintain a single winner per
        // case-insensitive command key, including overrides from this session.
        debug_assert_eq!(self.entries.len(), self.by_name.len());
        let indices: Vec<_> = if limit == usize::MAX {
            self.entries
                .iter()
                .enumerate()
                .filter_map(|(i, c)| crate::ranking::match_class(&c.name, prefix, fuzzy).map(|_| i))
                .collect()
        } else {
            crate::ranking::command_window(
                self.entries.iter().map(|c| c.name.as_str()),
                prefix,
                fuzzy,
                learning.0,
                learning.1,
                limit,
            )
        };
        let mut candidates = Vec::with_capacity(indices.len());
        for index in indices {
            let command = &self.entries[index];
            let (description, description_source) = self.command_description(command, overrides);
            candidates.push(Candidate {
                label: command.name.clone(),
                insert_text: format_insert(&command.name, context, false),
                description,
                description_source: description_source.into(),
                kind: command.kind,
                id: format!("command:{}", command.name),
                detail: if command.kind == CandidateKind::Alias {
                    format!("别名目标：{}", self.resolve_command(&command.name))
                } else {
                    String::new()
                },
                source: match &command.executable_path {
                    Some(path) => path.display().to_string(),
                    None if self
                        .session_commands
                        .contains_key(&command_key(&command.name)) =>
                    {
                        "PowerShell 会话".into()
                    }
                    None => "PowerShell 系统模块".into(),
                },
                append_space: true,
                ..Default::default()
            });
        }
        // Unbounded plans receive their hints during the shared merge.
        if limit != usize::MAX && fuzzy {
            for candidate in &mut candidates {
                if crate::ranking::match_class(&candidate.label, prefix, true) == Some(3) {
                    candidate.match_reason = "拼写纠正，按 Tab 确认".into();
                }
            }
        }
        candidates
    }

    fn command_description(
        &self,
        command: &IndexedCommand,
        overrides: &BTreeMap<String, String>,
    ) -> (String, &'static str) {
        // Let a configured description for the actual candidate win first.
        // This is important for aliases and locally-installed tools: the
        // visible name is the key a user can recognize and customize.
        if let Some(description) = override_value(overrides, &command.name) {
            return (description, "user");
        }

        let (resolved, alias_targets) = self.resolve_command_with_alias_targets(&command.name);
        // An alias can point at a locally-defined command that is not in the
        // static catalog. Give that target a chance to provide its own
        // configured description before falling back to the alias source.
        // Preserve each raw target spelling here: `cd` is itself an alias for
        // `Set-Location`, and a user may intentionally configure `cd` and
        // `Set-Location` differently.
        for target in &alias_targets {
            if let Some(description) = override_value(overrides, target) {
                return (description, "user");
            }
        }
        if let Some(description) = override_value(overrides, &resolved) {
            return (description, "user");
        }

        if let Some(canonical) = specs::canonical_command(&resolved) {
            if let Some(description) = override_value(overrides, canonical) {
                return (description, "user");
            }
            if let Some(description) = specs::describe_command(canonical) {
                return (description.to_owned(), "builtin");
            }
        }

        if command.kind == CandidateKind::Command
            && let Some(desc) = blueberry_catalog::root_description(&resolved)
        {
            return (desc.to_owned(), "");
        }

        // Keep unknown descriptions factual. In particular, do not display a
        // function body or an arbitrary alias definition as if it were a
        // human-authored command description. Alias targets are limited to
        // their first decoded token so arguments and bodies never leak into
        // the menu.
        let label = match command.kind {
            CandidateKind::Alias => "命令别名",
            CandidateKind::Function => "会话函数",
            CandidateKind::Cmdlet => "PowerShell 命令",
            _ => "本地程序",
        };
        (label.to_owned(), "")
    }

    pub fn executable(&self, command: &str) -> Option<PathBuf> {
        let mut name = decode_power_shell(command);
        for _ in 0..MAX_ALIAS_DEPTH {
            if name.contains(['/', '\\']) {
                return Some(PathBuf::from(name));
            }
            if let Some(i) = self.by_name.get(&command_key(&name)) {
                let entry = &self.entries[*i];
                if entry.kind == CandidateKind::Alias {
                    name = first_definition_token(&entry.definition)?;
                    continue;
                }
                if entry.kind != CandidateKind::Command {
                    return None;
                }
                return entry.executable_path.clone();
            }
            if without_program_extension(&name.to_ascii_lowercase()).is_some() {
                return split_path(OsStr::new(&self.context.path))
                    .into_iter()
                    .map(|p| p.join(&name))
                    .find(|p| p.is_file());
            }
            return None;
        }
        None
    }
    pub fn has_command(&self, command: &str) -> bool {
        self.by_name.contains_key(&command_key(command))
    }
    pub fn purpose_search(
        &self,
        catalog: &crate::spec_catalog::Catalog,
        line: &str,
        cursor: usize,
        supplied: Option<&InputContext>,
        limit: usize,
        overrides: &BTreeMap<String, String>,
    ) -> Completion {
        let derived = self.input_context(line, cursor);
        let context = supplied.unwrap_or(&derived);
        let mut result = Completion {
            replace_start: context.replace_start,
            replace_end: context.replace_end,
            ..Default::default()
        };
        if context.suppressed
            || line
                .get(context.replace_start..context.replace_end)
                .is_none()
        {
            return result;
        }
        let query = context.prefix.trim_matches(['\'', '"']).to_lowercase();
        if query.is_empty() {
            return result;
        }
        let mut choices = Vec::new();
        if context.command_position {
            for node in catalog.nodes.values() {
                let root = node.path.split_whitespace().next().unwrap_or("");
                let mut path = node.path.as_str();
                let mut reachable = true;
                while let Some((parent, _)) = path.rsplit_once(' ') {
                    if !catalog
                        .nodes
                        .get(parent)
                        .is_some_and(|n| n.children.iter().any(|c| c == path))
                    {
                        reachable = false;
                        break;
                    }
                    path = parent;
                }
                if !self.has_command(root) || !reachable {
                    continue;
                }
                choices.push(Candidate {
                    label: node.path.clone(),
                    insert_text: node.path.clone(),
                    description: node.description.clone(),
                    detail: node.detail.clone(),
                    id: node.path.clone(),
                    source: node.source.clone(),
                    kind: CandidateKind::Command,
                    append_space: true,
                    ..Default::default()
                });
            }
            // Session-only functions and aliases are useful even without a catalog entry.
            let token = TokenContext::from(
                line,
                &Token {
                    start: context.replace_start,
                    end: context.replace_end,
                    raw: context.prefix.clone(),
                    separator: false,
                },
                cursor,
            );
            choices.extend(self.command_candidates(
                "",
                &token,
                MAX_RESULTS,
                overrides,
                false,
                (None, Path::new("")),
            ));
        } else {
            for prefix in ["", "-"] {
                if let Some(found) = catalog.lookup_unfiltered(
                    &self.resolve_command(&context.command),
                    &context.arguments,
                    prefix,
                ) {
                    result.argument_hint = found.argument_hint;
                    choices.extend(found.candidates.into_iter().map(|c| Candidate {
                        label: c.name.clone(),
                        insert_text: c.name,
                        description: c.description,
                        detail: c.detail,
                        id: c.key,
                        source: c.source,
                        kind: c.kind,
                        append_space: c.append_space,
                        ..Default::default()
                    }));
                }
            }
        }
        let mut scored = Vec::new();
        let mut seen = HashSet::new();
        for mut candidate in choices {
            if !seen.insert(candidate.id.clone()) {
                continue;
            }
            if let Some(text) = overrides.get(&candidate.id) {
                candidate.description = text.clone();
                candidate.description_source = "user".into();
            }
            let keywords = catalog
                .nodes
                .get(&candidate.id)
                .map(|n| n.keywords.join(" "))
                .unwrap_or_default()
                .to_lowercase();
            let (score, reason) = if candidate.label.to_lowercase().contains(&query) {
                (0, "命令名")
            } else if keywords.contains(&query) {
                (1, "用途关键词")
            } else if candidate.description.to_lowercase().contains(&query) {
                (2, "用途说明")
            } else {
                continue;
            };
            candidate.match_reason = reason.into();
            crate::knowledge::annotate(&mut candidate);
            crate::completion::preserve_suffix(
                &mut candidate,
                line,
                cursor,
                result.replace_start,
                result.replace_end,
            );
            scored.push((score, candidate));
        }
        scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.label.cmp(&b.1.label)));
        result.candidates = scored.into_iter().take(limit).map(|(_, c)| c).collect();
        result
    }

    fn resolve_command(&self, command: &str) -> String {
        self.resolve_command_with_alias_targets(command).0
    }

    fn resolve_command_with_alias_targets(&self, command: &str) -> (String, Vec<String>) {
        let mut current = decode_power_shell(command).trim().to_owned();
        let mut visited = HashSet::new();
        let mut alias_targets = Vec::new();
        for _ in 0..MAX_ALIAS_DEPTH {
            let key = command_key(&current);
            if key.is_empty() || !visited.insert(key.clone()) {
                break;
            }

            // Resolve a session alias before asking specs to canonicalize the
            // name. An alias is allowed to shadow a known external command.
            if let Some(index) = self
                .by_name
                .get(&key)
                .and_then(|position| self.entries.get(*position))
                && index.kind == CandidateKind::Alias
            {
                let Some(target) = first_definition_token(&index.definition) else {
                    break;
                };
                alias_targets.push(target.clone());
                current = target;
                continue;
            }

            // An explicit executable may bypass an alias (curl.exe vs curl
            // on Windows PowerShell). Keep the name through subsequent
            // context resolution. The catalog normalizes it at lookup time.
            if without_program_extension(&key).is_none()
                && let Some(canonical) = specs::canonical_command(&current)
            {
                return (canonical.to_owned(), alias_targets);
            }
            return (current, alias_targets);
        }
        (current, alias_targets)
    }
}

fn current_context() -> CacheContext {
    let path = env::var_os("PATH").unwrap_or_default();
    let pathext =
        env::var_os("PATHEXT").unwrap_or_else(|| OsStr::new(DEFAULT_PATHEXT).to_os_string());
    context_for_env(&path, &pathext)
}

fn context_for_env(path: &OsStr, pathext: &OsStr) -> CacheContext {
    CacheContext {
        path: path.to_string_lossy().into_owned(),
        pathext: pathext.to_string_lossy().into_owned(),
        directories: split_path(path)
            .into_iter()
            .map(|directory| directory_stamp(&directory))
            .collect(),
    }
}

fn directory_stamp(path: &Path) -> DirectoryStamp {
    if is_remote_path(path) || path_resolves_remote(path) {
        return DirectoryStamp {
            path: path.to_string_lossy().into_owned(),
            modified: None,
            accessible: true,
            denied_tree: false,
        };
    }
    match fs::metadata(path) {
        Ok(metadata) => DirectoryStamp {
            path: path.to_string_lossy().into_owned(),
            modified: metadata
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos()),
            accessible: true,
            denied_tree: false,
        },
        Err(error) => DirectoryStamp {
            path: path.to_string_lossy().into_owned(),
            modified: None,
            accessible: !is_scan_access_error(&error),
            denied_tree: blocked_by_parent(path, &error),
        },
    }
}

// A machine PATH can inherit a different account's private tree. Only exclude
// it from the set searchable by this identity when the OS denies *both*
// metadata and enumeration of the leaf and its parent. A sharing violation,
// a failing entry or a directory that was accessible at scan start still
// invalidates discovery. Re-probe on every load and explicit refresh.
fn blocked_by_parent(path: &Path, error: &io::Error) -> bool {
    cfg!(windows)
        && path.is_absolute()
        && !is_remote_path(path)
        && error.raw_os_error() == Some(5)
        && path.parent().is_some_and(|parent| {
            fs::symlink_metadata(parent).is_err_and(|e| e.raw_os_error() == Some(5))
                && [parent, path]
                    .iter()
                    .all(|p| fs::read_dir(p).is_err_and(|e| e.raw_os_error() == Some(5)))
        })
}

fn is_remote_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    if text.starts_with("//") {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("\\\\?\\unc\\") || lower.starts_with("\\\\.\\unc\\") {
        return true;
    }
    // Verbatim disk paths (\\?\\C:\\...) and device/volume paths are
    // local. A normal double-backslash path without a verbatim disk prefix is
    // a UNC path and therefore remote.
    lower.starts_with("\\\\") && !lower.starts_with("\\\\?\\") && !lower.starts_with("\\\\.\\")
}

fn path_resolves_remote(path: &Path) -> bool {
    matches!(symlink_target_status(path), LinkStatus::Remote)
}

pub(crate) fn local_link(path: &Path) -> bool {
    matches!(symlink_target_status(path), LinkStatus::Local)
}

fn symlink_target_status(path: &Path) -> LinkStatus {
    let mut current = path.to_owned();
    for _ in 0..MAX_SYMLINK_DEPTH {
        if is_remote_path(&current) {
            return LinkStatus::Remote;
        }
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) => {
                return if error.kind() == io::ErrorKind::NotFound {
                    LinkStatus::Dangling
                } else {
                    LinkStatus::Inaccessible
                };
            }
        };
        if !metadata.file_type().is_symlink() {
            return LinkStatus::Local;
        }
        let target = match fs::read_link(&current) {
            Ok(target) => target,
            Err(error) => {
                return if error.kind() == io::ErrorKind::NotFound {
                    LinkStatus::Dangling
                } else {
                    LinkStatus::Inaccessible
                };
            }
        };
        if is_remote_path(&target) {
            return LinkStatus::Remote;
        }
        current = if target.is_absolute() {
            target
        } else {
            current
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(target)
        };
    }
    LinkStatus::Inaccessible
}

fn is_scan_access_error(error: &io::Error) -> bool {
    !matches!(
        error.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::InvalidData
    )
}

fn split_path(path: &OsStr) -> Vec<PathBuf> {
    env::split_paths(path).collect()
}

fn parse_pathext(value: &OsStr) -> Vec<String> {
    let text = value.to_string_lossy();
    let mut result = Vec::new();
    for extension in text.split(';') {
        let extension = extension.trim();
        if extension.is_empty() {
            continue;
        }
        let extension = if extension.starts_with('.') {
            extension.to_owned()
        } else {
            format!(".{extension}")
        };
        let extension = extension.to_ascii_lowercase();
        if !result.contains(&extension) {
            result.push(extension);
        }
    }
    result
}

fn executable_stem(name: &str, extensions: &[String]) -> Option<(String, usize)> {
    let lower = name.to_ascii_lowercase();
    extensions.iter().enumerate().find_map(|(rank, extension)| {
        if lower.ends_with(extension) && name.len() > extension.len() {
            Some((name[..name.len() - extension.len()].to_owned(), rank))
        } else {
            None
        }
    })
}

fn inspect_executable(entry: &fs::DirEntry, extensions: &[String]) -> EntryInspection {
    // Filter by PATHEXT before following a link. This keeps the ordinary
    // directory path cheap and avoids touching unrelated (possibly remote)
    // symlink targets.
    let name = entry.file_name().to_string_lossy().into_owned();
    #[cfg(unix)]
    if extensions.is_empty() {
        use std::os::unix::fs::PermissionsExt;
        if name.chars().any(char::is_control) {
            return EntryInspection::Ignore;
        }
        let path = entry.path();
        if !fs::metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        {
            return EntryInspection::Ignore;
        }
        return EntryInspection::Candidate(FoundCommand {
            extension_rank: 0,
            lower_name: name.to_ascii_lowercase(),
            stem: name,
            executable_path: path,
        });
    }
    let Some((stem, extension_rank)) = executable_stem(&name, extensions) else {
        return EntryInspection::Ignore;
    };
    if stem.is_empty() {
        return EntryInspection::Ignore;
    }

    let file_type = match entry.file_type() {
        Ok(file_type) => file_type,
        Err(error) => {
            return if is_scan_access_error(&error) {
                EntryInspection::AccessError
            } else {
                EntryInspection::Ignore
            };
        }
    };
    let path = entry.path();
    if file_type.is_symlink() {
        match symlink_target_status(&path) {
            LinkStatus::Remote | LinkStatus::Dangling => return EntryInspection::Ignore,
            LinkStatus::Inaccessible => return EntryInspection::AccessError,
            LinkStatus::Local => {}
        }
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return EntryInspection::Ignore,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return EntryInspection::Ignore;
            }
            Err(_) => return EntryInspection::AccessError,
        }
    } else if !file_type.is_file() {
        return EntryInspection::Ignore;
    }

    EntryInspection::Candidate(FoundCommand {
        extension_rank,
        lower_name: name.to_ascii_lowercase(),
        stem,
        executable_path: path,
    })
}

fn shell_kind(kind: &str) -> CandidateKind {
    match kind.trim().to_ascii_lowercase().as_str() {
        "alias" => CandidateKind::Alias,
        "function" | "filter" => CandidateKind::Function,
        "cmdlet" => CandidateKind::Cmdlet,
        "subcommand" => CandidateKind::Subcommand,
        "option" | "parameter" => CandidateKind::Option,
        _ => CandidateKind::Command,
    }
}

fn command_priority(kind: &CandidateKind) -> u8 {
    match kind {
        CandidateKind::Alias => 4,
        CandidateKind::Function => 3,
        CandidateKind::Cmdlet => 2,
        CandidateKind::Command => 1,
        _ => 0,
    }
}

fn command_key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

fn without_program_extension(name: &str) -> Option<&str> {
    [".com", ".exe", ".bat", ".cmd"]
        .iter()
        .find_map(|extension| name.strip_suffix(extension))
}

fn first_definition_token(definition: &str) -> Option<String> {
    lex_line(definition)
        .into_iter()
        .find(|token| !token.separator)
        .map(|token| decode_power_shell(&token.raw))
}

fn definition_path(definition: &str) -> Option<PathBuf> {
    let token = first_definition_token(definition)?;
    let lower = token.to_ascii_lowercase();
    if token.contains(['/', '\\'])
        || [".com", ".exe", ".bat", ".cmd"]
            .iter()
            .any(|extension| lower.ends_with(extension))
    {
        Some(PathBuf::from(token))
    } else {
        None
    }
}

fn override_value(overrides: &BTreeMap<String, String>, key: &str) -> Option<String> {
    // Spec keys are case-sensitive because option spelling can carry meaning
    // (for example, git -C and git -c). Command canonicalization happens
    // before this helper is called.
    overrides.get(key).cloned()
}

fn preceding_arguments(
    tokens: &[Token],
    segment_start: usize,
    current_start: usize,
) -> Vec<String> {
    tokens
        .iter()
        .filter(|token| {
            !token.separator && token.start >= segment_start && token.start < current_start
        })
        .map(|token| decode_power_shell(&token.raw))
        .skip(1)
        .collect()
}

fn clamp_cursor(line: &str, cursor: usize) -> usize {
    let mut cursor = cursor.min(line.len());
    while cursor > 0 && !line.is_char_boundary(cursor) {
        cursor -= 1;
    }
    cursor
}

#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) raw: String,
    pub(crate) separator: bool,
}

pub(crate) fn lex_line(line: &str) -> Vec<Token> {
    let bytes = line.as_bytes();
    let mut tokens = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let character = line[cursor..].chars().next().unwrap();
        if character.is_whitespace() {
            cursor += character.len_utf8();
            continue;
        }
        if is_separator_at(bytes, cursor) {
            let start = cursor;
            if cursor + 1 < bytes.len()
                && ((bytes[cursor] == b'&' && bytes[cursor + 1] == b'&')
                    || (bytes[cursor] == b'|' && bytes[cursor + 1] == b'|'))
            {
                cursor += 2;
            } else {
                cursor += 1;
            }
            tokens.push(Token {
                start,
                end: cursor,
                raw: line[start..cursor].to_owned(),
                separator: true,
            });
            continue;
        }

        let start = cursor;
        let mut quote = 0u8;
        while cursor < bytes.len() {
            let byte = bytes[cursor];
            if quote == 0 {
                // Treat braces and parentheses in a braced environment name
                // as part of the token, not as new command boundaries.
                if line[cursor..]
                    .get(..6)
                    .is_some_and(|head| head.eq_ignore_ascii_case("${env:"))
                {
                    cursor += 6;
                    if let Some(close) = line[cursor..].find('}') {
                        cursor += close + 1;
                    } else {
                        cursor = line.len();
                    }
                    continue;
                }
                if line[cursor..]
                    .chars()
                    .next()
                    .map(char::is_whitespace)
                    .unwrap_or(false)
                    || is_separator_at(bytes, cursor)
                {
                    break;
                }
                if byte == b'\'' || byte == b'"' {
                    quote = byte;
                    cursor += 1;
                    continue;
                }
                if byte == b'`' {
                    cursor += 1;
                    skip_one_char(bytes, &mut cursor);
                    continue;
                }
                cursor += line[cursor..].chars().next().unwrap().len_utf8();
                continue;
            }
            if quote == b'\'' {
                if byte == b'\'' {
                    if cursor + 1 < bytes.len() && bytes[cursor + 1] == b'\'' {
                        cursor += 2;
                    } else {
                        quote = 0;
                        cursor += 1;
                    }
                } else {
                    cursor += line[cursor..].chars().next().unwrap().len_utf8();
                }
            } else if byte == b'`' {
                cursor += 1;
                skip_one_char(bytes, &mut cursor);
            } else if byte == b'"' {
                quote = 0;
                cursor += 1;
            } else {
                cursor += line[cursor..].chars().next().unwrap().len_utf8();
            }
        }
        tokens.push(Token {
            start,
            end: cursor,
            raw: line[start..cursor].to_owned(),
            separator: false,
        });
    }
    tokens
}

fn skip_one_char(bytes: &[u8], cursor: &mut usize) {
    if *cursor < bytes.len() {
        if let Ok(text) = std::str::from_utf8(&bytes[*cursor..])
            && let Some(character) = text.chars().next()
        {
            *cursor += character.len_utf8();
            return;
        }
        *cursor = (*cursor + 1).min(bytes.len());
    }
}

fn is_separator_at(bytes: &[u8], cursor: usize) -> bool {
    matches!(
        bytes.get(cursor),
        Some(b';' | b'|' | b'&' | b'<' | b'>' | b'(' | b')' | b'{' | b'}')
    )
}

fn current_token(line: &str, tokens: &[Token], cursor: usize) -> Token {
    if let Some(token) = tokens
        .iter()
        .find(|token| !token.separator && token.start <= cursor && cursor <= token.end)
    {
        return token.clone();
    }
    // At a separator, completion belongs to the segment after that separator;
    // at whitespace, an empty token starts exactly at the cursor.
    let _ = line;
    Token {
        start: cursor,
        end: cursor,
        raw: String::new(),
        separator: false,
    }
}

fn segment_start(tokens: &[Token], current_start: usize) -> usize {
    tokens
        .iter()
        .filter(|token| token.separator && token.end <= current_start)
        .map(|token| token.end)
        .max()
        .unwrap_or(0)
}

#[derive(Clone, Debug)]
struct TokenContext {
    value_before: String,
    quote_char: Option<u8>,
    quoted: bool,
    closed: bool,
}

impl TokenContext {
    fn from(line: &str, token: &Token, cursor: usize) -> Self {
        let before_end = cursor.min(token.end).max(token.start);
        let prefix_raw = if before_end >= token.start {
            &line[token.start..before_end]
        } else {
            ""
        };
        let (quote_char, closed) = analyze_quotes(&token.raw);
        Self {
            value_before: decode_power_shell(prefix_raw),
            quote_char,
            quoted: token
                .raw
                .as_bytes()
                .first()
                .is_some_and(|byte| *byte == b'\'' || *byte == b'"'),
            closed,
        }
    }
}

pub(crate) fn analyze_quotes(raw: &str) -> (Option<u8>, bool) {
    let bytes = raw.as_bytes();
    let mut quote = 0u8;
    let mut first_quote = None;
    let mut cursor = 0;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if quote == 0 {
            if byte == b'\'' || byte == b'"' {
                first_quote.get_or_insert(byte);
                quote = byte;
                cursor += 1;
                continue;
            }
            if byte == b'`' {
                cursor += 1;
                skip_one_char(bytes, &mut cursor);
                continue;
            }
            cursor += raw[cursor..].chars().next().unwrap().len_utf8();
        } else if quote == b'\'' {
            if byte == b'\'' {
                if cursor + 1 < bytes.len() && bytes[cursor + 1] == b'\'' {
                    cursor += 2;
                } else {
                    quote = 0;
                    cursor += 1;
                }
            } else {
                cursor += raw[cursor..].chars().next().unwrap().len_utf8();
            }
        } else if byte == b'`' {
            cursor += 1;
            skip_one_char(bytes, &mut cursor);
        } else if byte == b'"' {
            quote = 0;
            cursor += 1;
        } else {
            cursor += raw[cursor..].chars().next().unwrap().len_utf8();
        }
    }
    (first_quote, quote == 0 && first_quote.is_some())
}

pub fn space_after(text: &str) -> bool {
    let (quote, closed) = analyze_quotes(text);
    quote.is_none() || closed
}

pub(crate) fn decode_power_shell(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut result = String::new();
    let mut quote = 0u8;
    let mut cursor = 0;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if quote == 0 {
            if byte == b'\'' || byte == b'"' {
                quote = byte;
                cursor += 1;
            } else if byte == b'`' {
                cursor += 1;
                if cursor < bytes.len() {
                    append_one_char(raw, &mut cursor, &mut result);
                }
            } else {
                append_one_char(raw, &mut cursor, &mut result);
            }
        } else if quote == b'\'' {
            if byte == b'\'' {
                if cursor + 1 < bytes.len() && bytes[cursor + 1] == b'\'' {
                    result.push('\'');
                    cursor += 2;
                } else {
                    quote = 0;
                    cursor += 1;
                }
            } else {
                append_one_char(raw, &mut cursor, &mut result);
            }
        } else if byte == b'`' {
            cursor += 1;
            if cursor < bytes.len() {
                append_one_char(raw, &mut cursor, &mut result);
            }
        } else if byte == b'"' {
            quote = 0;
            cursor += 1;
        } else {
            append_one_char(raw, &mut cursor, &mut result);
        }
    }
    result
}

fn append_one_char(raw: &str, cursor: &mut usize, result: &mut String) {
    if let Some(character) = raw[*cursor..].chars().next() {
        result.push(character);
        *cursor += character.len_utf8();
    } else {
        *cursor += 1;
    }
}

pub fn format_value(value: &str, line: &str, context: &InputContext, cursor: usize) -> String {
    format_value_with_mode(
        value,
        line,
        context,
        cursor,
        crate::invocation::ArgumentMode::PowerShell,
    )
}

pub fn format_value_with_mode(
    value: &str,
    line: &str,
    context: &InputContext,
    cursor: usize,
    mode: crate::invocation::ArgumentMode,
) -> String {
    let Some(raw) = line.get(context.replace_start..context.replace_end) else {
        return String::new();
    };
    let token = Token {
        start: context.replace_start,
        end: context.replace_end,
        raw: raw.into(),
        separator: false,
    };
    if matches!(
        mode,
        crate::invocation::ArgumentMode::NativeLegacy
            | crate::invocation::ArgumentMode::Posix
            | crate::invocation::ArgumentMode::Fish
    ) {
        crate::invocation::literal(value, mode)
    } else {
        format_insert(value, &TokenContext::from(line, &token, cursor), true)
    }
}

fn comment_at_cursor(line: &str, cursor: usize) -> bool {
    let before = &line[..cursor];
    let mut quote = None;
    let mut escaped = false;
    let mut comment = false;
    let mut boundary = true;
    for character in before.chars() {
        if comment {
            if character == '\n' {
                comment = false;
                boundary = true;
            }
            continue;
        }
        if escaped {
            escaped = false;
            boundary = false;
            continue;
        }
        if character == '`' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if character == active {
                quote = None;
            }
            continue;
        }
        if character == '\'' || character == '"' {
            quote = Some(character);
        } else if character == '#' && boundary {
            comment = true;
        }
        boundary = character.is_whitespace() || matches!(character, ';' | '|' | '{' | '}');
    }
    comment
}

fn format_insert(text: &str, context: &TokenContext, path_value: bool) -> String {
    if context.quoted {
        let quote = context.quote_char.unwrap_or(b'\'');
        let mut result = String::new();
        result.push(quote as char);
        result.push_str(&escape_for_quote(text, quote));
        if context.closed {
            result.push(quote as char);
        }
        return result;
    }
    if path_value && needs_literal_quote(text) {
        return format!("'{}'", escape_for_quote(text, b'\''));
    }
    text.to_owned()
}

fn escape_for_quote(text: &str, quote: u8) -> String {
    if quote == b'\'' {
        text.replace('\'', "''")
    } else {
        let mut result = String::with_capacity(text.len());
        for character in text.chars() {
            if matches!(character, '`' | '"' | '$') {
                result.push('`');
            }
            result.push(character);
        }
        result
    }
}

fn needs_literal_quote(text: &str) -> bool {
    text.is_empty()
        || text.chars().any(|character| {
            character.is_whitespace()
                || matches!(
                    character,
                    ';' | '|'
                        | '&'
                        | '<'
                        | '>'
                        | '('
                        | ')'
                        | '{'
                        | '}'
                        | '\''
                        | '"'
                        | '`'
                        | '*'
                        | '?'
                        | '['
                        | ']'
                        | ','
                        | '$'
                        | '@'
                )
        })
        || text.starts_with('#')
}

fn filesystem_candidates(
    cwd: &Path,
    value: &str,
    context: &TokenContext,
    limit: usize,
) -> Vec<Candidate> {
    if limit == 0 {
        return Vec::new();
    }
    let (directory_text, name_prefix) = match value.rfind(['/', '\\']) {
        Some(index) => (&value[..index + 1], &value[index + 1..]),
        None => ("", value),
    };
    let directory = resolve_directory(cwd, directory_text);
    if is_remote_path(cwd)
        || is_remote_path(&directory)
        || path_resolves_remote(cwd)
        || path_resolves_remote(&directory)
    {
        return Vec::new();
    }
    let read_dir = match fs::read_dir(&directory) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    let prefix_lower = name_prefix.to_ascii_lowercase();
    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.to_ascii_lowercase().starts_with(&prefix_lower) {
            continue;
        }
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            match symlink_target_status(&path) {
                LinkStatus::Remote | LinkStatus::Dangling | LinkStatus::Inaccessible => continue,
                LinkStatus::Local => {}
            }
        }
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        entries.push((name.to_ascii_lowercase(), name, metadata.is_dir()));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));

    let separator = value
        .rfind(['/', '\\'])
        .and_then(|index| value[index..].chars().next())
        .unwrap_or_else(path_separator);
    let mut candidates = Vec::new();
    for (_, name, is_directory) in entries {
        let mut insert = String::with_capacity(directory_text.len() + name.len() + 1);
        insert.push_str(directory_text);
        insert.push_str(&name);
        if is_directory {
            insert.push(separator);
        }
        candidates.push(Candidate {
            label: name.clone(),
            insert_text: format_insert(&insert, context, true),
            description: if is_directory {
                "目录".to_owned()
            } else {
                "文件".to_owned()
            },
            kind: if is_directory {
                CandidateKind::Directory
            } else {
                CandidateKind::File
            },
            id: format!("path:{}", directory.join(&name).display()),
            source: directory.display().to_string(),
            ..Default::default()
        });
        if candidates.len() >= limit {
            break;
        }
    }
    candidates
}

fn resolve_directory(cwd: &Path, directory_text: &str) -> PathBuf {
    if directory_text.is_empty() {
        return cwd.to_owned();
    }
    let trailing_separator = directory_text
        .chars()
        .last()
        .filter(|character| matches!(character, '/' | '\\'));
    let mut path_text = directory_text.trim_end_matches(['/', '\\']).to_owned();
    if path_text.is_empty() {
        path_text.push(trailing_separator.unwrap_or_else(path_separator));
    } else if path_text.len() == 2
        && path_text.as_bytes()[1] == b':'
        && trailing_separator.is_some()
    {
        // Trimming C:\\ to C: turns a drive-relative path into a drive root.
        path_text.push(trailing_separator.unwrap());
    }
    if (path_text == "~" || path_text.starts_with("~/") || path_text.starts_with("~\\"))
        && let Some(home) = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"))
    {
        let suffix = path_text[1..].trim_start_matches(['/', '\\']);
        return if suffix.is_empty() {
            PathBuf::from(home)
        } else {
            PathBuf::from(home).join(suffix)
        };
    }
    let candidate = PathBuf::from(&path_text);
    if candidate.is_absolute() {
        candidate
    } else {
        cwd.join(candidate)
    }
}

fn path_separator() -> char {
    if cfg!(windows) { '\\' } else { '/' }
}

pub use blueberry_core::replace_file;

#[cfg(test)]
mod directory_cache_tests {
    use super::*;

    #[test]
    fn final_scan_transfers_entries_and_keeps_the_same_cache_format() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bin");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("blueberry_fixture.exe");
        fs::write(&path, "").unwrap();
        let ext = OsStr::new(".EXE");
        let scan = || Discovery::new(dir.as_os_str(), ext);
        let owned = tmp.path().join("owned.json");
        assert!(scan().into_index().save(&owned).is_err());
        let mut discovery = scan();
        while !discovery.step() {}
        let reference = tmp.path().join("snapshot.json");
        discovery.snapshot().save(&reference).unwrap();
        let allocation = discovery.index.entries.as_ptr();
        let mut index = discovery.into_index();
        assert_eq!(index.entries.as_ptr(), allocation);
        index.replace_shell_commands(vec![]);
        index.save(&owned).unwrap();
        assert_eq!(fs::read(reference).unwrap(), fs::read(&owned).unwrap());
        let restored = CommandIndex::load_with_env(&owned, dir.as_os_str(), ext).unwrap();
        assert_eq!(restored.executable("blueberry_fixture"), Some(path));
    }

    #[test]
    fn denied_tree_cannot_reuse_a_snapshot_after_permissions_change() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bin");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("visible.exe"), "").unwrap();
        let cache = tmp.path().join("commands.json");
        let ext = OsStr::new(".EXE");
        let mut scan = Discovery::new(dir.as_os_str(), ext);
        let stamp = &mut scan.index.context.directories[0];
        stamp.accessible = false;
        stamp.denied_tree = true;
        stamp.modified = None;
        let mut old = scan.snapshot();
        old.complete = true;
        old.save(&cache).unwrap();
        assert!(CommandIndex::load_with_env(&cache, dir.as_os_str(), ext).is_err());
        while !scan.step() {}
        assert!(!scan.is_complete());
        assert!(scan.snapshot().save(&cache).is_err());
        assert!(
            scan.diagnostics()
                .iter()
                .any(|s| s.contains("permissions changed"))
        );
        assert!(!blocked_by_parent(&dir, &io::Error::from_raw_os_error(5)));
        assert!(!blocked_by_parent(&dir, &io::Error::from_raw_os_error(32)));
        assert!(!blocked_by_parent(
            Path::new("relative"),
            &io::Error::from_raw_os_error(5)
        ));
    }

    #[test]
    fn fragments_preserve_shadowed_entries_and_partial_scans_are_not_full_hits() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("commands.json");
        let dirs = [tmp.path().join("a"), tmp.path().join("b")];
        for dir in &dirs {
            fs::create_dir(dir).unwrap();
            fs::write(dir.join("app.exe"), "").unwrap();
        }
        let path = env::join_paths(&dirs).unwrap();
        let ext = OsStr::new(".EXE");
        let mut first = Discovery::new(&path, ext);
        // Simulate a third, unreadable PATH entry independently of test permissions.
        first.access_error = true;
        while !first.step() {}
        let partial = first.snapshot();
        assert!(!partial.is_complete());
        assert!(partial.save(&file).is_err());
        partial.save_directories(&file, replace_file).unwrap();
        let mut second = Discovery::new(&path, ext);
        second.reuse_directories(&file);
        second
            .reuse
            .get_mut(dirs[0].to_str().unwrap())
            .unwrap()
            .stamp
            .modified = None;
        fs::remove_file(dirs[0].join("app.exe")).unwrap();
        while !second.step() {}
        assert_eq!(second.reused_directories(), 1);
        assert_eq!(
            second.snapshot().executable("app"),
            Some(dirs[1].join("app.exe"))
        );
        let mut other = Discovery::new(&path, OsStr::new(".CMD"));
        other.reuse_directories(&file);
        while !other.step() {}
        assert_eq!(other.reused_directories(), 0);
        assert!(other.snapshot().executable("app").is_none());
        fs::write(file.with_extension("directories.json"), "{").unwrap();
        let mut damaged = Discovery::new(&path, ext);
        damaged.reuse_directories(&file);
        while !damaged.step() {}
        assert_eq!(damaged.reused_directories(), 0);
        assert!(damaged.snapshot().executable("app").is_some());
    }
}
