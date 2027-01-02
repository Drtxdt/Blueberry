//! Deterministic match classes and local, hashed acceptance statistics.
use crate::model::Candidate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, RwLock, mpsc},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_ENTRIES: usize = 10_000;
const RETENTION_SECONDS: u64 = 90 * 24 * 60 * 60;

/// A smaller class always wins, independently of past selections.
pub fn match_class(label: &str, prefix: &str, fuzzy: bool) -> Option<u8> {
    if label.is_ascii() && prefix.is_ascii() {
        if let Some(head) = label.get(..prefix.len())
            && head.eq_ignore_ascii_case(prefix)
        {
            return Some(u8::from(label.len() != prefix.len()));
        }
        if !fuzzy {
            return None;
        }
        let mut haystack = label.bytes();
        if prefix
            .bytes()
            .all(|needle| haystack.any(|ch| ch.eq_ignore_ascii_case(&needle)))
        {
            return Some(2);
        }
        if prefix.len() < 3 || label.len().abs_diff(prefix.len()) > 1 {
            return None;
        }
        return one_edit_apart(&label.to_ascii_lowercase(), &prefix.to_ascii_lowercase())
            .then_some(3);
    }
    let label = label.to_lowercase();
    let prefix = prefix.to_lowercase();
    if label == prefix {
        return Some(0);
    }
    if label.starts_with(&prefix) {
        return Some(1);
    }
    if !fuzzy || prefix.is_empty() {
        return None;
    }
    let mut chars = label.chars();
    if prefix
        .chars()
        .all(|needle| chars.by_ref().any(|c| c == needle))
    {
        return Some(2);
    }
    if prefix.chars().count() >= 3 && one_edit_apart(&label, &prefix) {
        return Some(3);
    }
    None
}

fn one_edit_apart(left: &str, right: &str) -> bool {
    let a: Vec<_> = left.chars().collect();
    let b: Vec<_> = right.chars().collect();
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        if a.len() == b.len() {
            if i + 1 < a.len() && a[i] == b[j + 1] && a[i + 1] == b[j] {
                i += 2;
                j += 2;
            } else {
                i += 1;
                j += 1;
            }
        } else if a.len() > b.len() {
            i += 1;
        } else {
            j += 1;
        }
    }
    edits + usize::from(i < a.len() || j < b.len()) <= 1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Selection {
    count: u64,
    last: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSnapshot {
    schema: u32,
    salt: String,
    entries: BTreeMap<String, Selection>,
    /// Ephemeral counts of approved command IDs. No history is written to usage.json.
    #[serde(skip)]
    native: BTreeMap<String, u64>,
}
impl Default for UsageSnapshot {
    fn default() -> Self {
        Self {
            schema: 1,
            salt: uuid::Uuid::new_v4().to_string(),
            entries: BTreeMap::new(),
            native: BTreeMap::new(),
        }
    }
}
impl UsageSnapshot {
    pub fn load(path: &Path) -> Self {
        use std::io::Read;
        let mut bytes = Vec::new();
        let mut store = fs::File::open(path)
            .ok()
            .and_then(|file| file.take(2_000_001).read_to_end(&mut bytes).ok())
            .filter(|_| bytes.len() <= 2_000_000)
            .and_then(|_| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|store| store.schema == 1 && !store.salt.is_empty())
            .unwrap_or_default();
        store.prune(now());
        store
    }
    fn key(&self, candidate: &str, project: &Path) -> String {
        let mut hash = Sha256::new();
        let project = project.to_string_lossy();
        for field in [self.salt.as_str(), project.as_ref(), candidate] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        format!("{:x}", hash.finalize())
    }
    fn record(&mut self, candidate: &str, project: &Path, now: u64) {
        let entry = self
            .entries
            .entry(self.key(candidate, project))
            .or_default();
        entry.count = entry.count.saturating_add(1);
        entry.last = now;
        self.prune(now);
    }
    fn prune(&mut self, now: u64) {
        self.entries.retain(|key, value| {
            key.len() == 64
                && key.bytes().all(|b| b.is_ascii_hexdigit())
                && now.saturating_sub(value.last) <= RETENTION_SECONDS
        });
        if self.entries.len() > MAX_ENTRIES {
            let mut order: Vec<_> = self
                .entries
                .iter()
                .map(|(key, value)| (value.last, key.clone()))
                .collect();
            order.sort();
            for (_, key) in order.into_iter().take(self.entries.len() - MAX_ENTRIES) {
                self.entries.remove(&key);
            }
        }
    }
    fn score(&self, candidate: &Candidate, project: &Path) -> (u64, u64) {
        self.score_id(candidate.identity(), project)
    }
    pub fn score_id(&self, identity: &str, project: &Path) -> (u64, u64) {
        let bonus = self.native.get(identity).copied().unwrap_or(0).min(8);
        if self.entries.is_empty() {
            return (bonus, 0);
        }
        self.entries
            .get(&self.key(identity, project))
            .map(|e| (e.count.saturating_add(bonus.min(4)), e.last))
            .unwrap_or((bonus, 0))
    }
}

/// Select from the deduplicated command index before building descriptions,
/// quoted edits and alias details. Keep the same ordering as the merged menu.
pub fn command_window<'a>(
    names: impl Iterator<Item = &'a str>,
    prefix: &str,
    fuzzy: bool,
    usage: Option<&UsageSnapshot>,
    project: &Path,
    limit: usize,
) -> Vec<usize> {
    let usage = usage.filter(|s| !s.entries.is_empty());
    let mut ranked = Vec::new();
    for (i, name) in names.enumerate() {
        if let Some(class) = match_class(name, prefix, fuzzy) {
            let score = usage
                .map(|s| s.score_id(&format!("command:{name}"), project))
                .unwrap_or_default();
            ranked.push((class, std::cmp::Reverse(score), name.len(), i));
        }
    }
    if ranked.len() > limit {
        ranked.select_nth_unstable(limit);
        ranked.truncate(limit);
    }
    ranked.sort_unstable();
    ranked.into_iter().map(|item| item.3).collect()
}

pub fn sort(
    candidates: &mut Vec<Candidate>,
    prefix: &str,
    fuzzy: bool,
    usage: Option<&UsageSnapshot>,
    project: &Path,
    limit: usize,
) {
    // Compute match class and usage only once. Input position is a final
    // deterministic tie breaker, including when we select only a top-K prefix.
    let mut ranked = Vec::with_capacity(candidates.len());
    for (index, mut candidate) in candidates.drain(..).enumerate() {
        let Some(class) = match_class(&candidate.label, prefix, fuzzy) else {
            continue;
        };
        if class == 3 && candidate.match_reason.is_empty() {
            candidate.match_reason = "拼写纠正，按 Tab 确认".into();
        }
        let score = usage
            .map(|s| s.score(&candidate, project))
            .unwrap_or_default();
        let command = matches!(
            candidate.kind,
            crate::model::CandidateKind::Command
                | crate::model::CandidateKind::Alias
                | crate::model::CandidateKind::Function
                | crate::model::CandidateKind::Cmdlet
        );
        // Stable sorting preserves the declared order of equal-quality spec
        // candidates. Executable names retain their familiar short-name order.
        let key = (
            class,
            // Distinct native flags such as Git -C and -c must not let
            // case folding or learned frequency displace the typed spelling.
            candidate.kind == crate::model::CandidateKind::Option
                && !candidate.label.starts_with(prefix),
            std::cmp::Reverse(score),
            if command { candidate.label.len() } else { 0 },
            index,
        );
        ranked.push((key, candidate));
    }
    if ranked.len() > limit {
        ranked.select_nth_unstable_by_key(limit, |x| x.0);
        ranked.truncate(limit);
    }
    ranked.sort_unstable_by_key(|x| x.0);
    candidates.extend(ranked.into_iter().map(|(_, c)| c));
}

enum Event {
    Accepted(String, PathBuf),
    Native(BTreeMap<String, u64>),
    Clear(mpsc::Sender<std::io::Result<()>>),
    Refresh,
    Stop,
}
pub struct Learning {
    sender: mpsc::Sender<Event>,
    snapshot: Arc<RwLock<Arc<UsageSnapshot>>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Learning {
    pub fn new(path: PathBuf) -> Self {
        let snapshot = Arc::new(RwLock::new(Arc::new(UsageSnapshot::default())));
        let (sender, receiver) = mpsc::channel();
        let shared = snapshot.clone();
        let thread = thread::spawn(move || {
            // The gate serializes clearing and saving across active hosts.
            // Its contents are a random clear generation, never selection data.
            let (mut store, mut generation, mut disk_stamp) = match usage_gate(&path) {
                Ok(gate) => (
                    UsageSnapshot::load(&path),
                    gate_generation(&gate),
                    stamp(&path),
                ),
                Err(_) => (UsageSnapshot::default(), Vec::new(), None),
            };
            store.prune(now());
            *shared.write().unwrap() = Arc::new(store.clone());
            let mut dirty = false;
            loop {
                let event = if dirty {
                    receiver.recv_timeout(Duration::from_millis(500))
                } else {
                    receiver
                        .recv()
                        .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                };
                let mut gate = match usage_gate(&path) {
                    Ok(gate) => gate,
                    Err(error) => {
                        match event {
                            Ok(Event::Clear(done)) => {
                                let _ = done.send(Err(error));
                            }
                            Ok(Event::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            _ => {}
                        }
                        continue;
                    }
                };
                let current_generation = gate_generation(&gate);
                if current_generation != generation
                    || (disk_stamp.is_some() && stamp(&path).is_none())
                {
                    store = UsageSnapshot::default();
                    generation = current_generation;
                    disk_stamp = None;
                    dirty = false;
                    *shared.write().unwrap() = Arc::new(store.clone());
                }
                match event {
                    Ok(Event::Accepted(id, project)) => {
                        store.record(&id, &project, now());
                        dirty = true;
                        *shared.write().unwrap() = Arc::new(store.clone());
                    }
                    Ok(Event::Native(prior)) => {
                        store.native = prior;
                        *shared.write().unwrap() = Arc::new(store.clone());
                    }
                    Ok(Event::Refresh) => {}
                    Ok(Event::Clear(done)) => {
                        let result = clear_usage(&path, &mut gate);
                        if result.is_ok() {
                            store = UsageSnapshot::default();
                            generation = gate_generation(&gate);
                            *shared.write().unwrap() = Arc::new(store.clone());
                            disk_stamp = None;
                            dirty = false;
                        }
                        let _ = done.send(result);
                    }
                    Ok(Event::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        if dirty {
                            let _ = save(&path, &store);
                        }
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if dirty && save(&path, &store).is_ok() {
                            dirty = false;
                            disk_stamp = stamp(&path);
                        }
                    }
                }
            }
        });
        Self {
            sender,
            snapshot,
            thread: Some(thread),
        }
    }
    pub fn snapshot(&self) -> Arc<UsageSnapshot> {
        self.snapshot.read().unwrap().clone()
    }
    pub fn set_history(&self, counts: BTreeMap<String, u64>) {
        let _ = self.sender.send(Event::Native(counts));
    }
    pub fn accepted(&self, id: &str, project: &Path) {
        let _ = self.sender.send(Event::Accepted(id.into(), project.into()));
    }
    /// Recheck an external clear after a shell command, outside input work.
    pub fn refresh(&self) {
        let _ = self.sender.send(Event::Refresh);
    }
    pub fn clear(&self) -> std::io::Result<()> {
        let (send, recv) = mpsc::channel();
        self.sender
            .send(Event::Clear(send))
            .map_err(std::io::Error::other)?;
        recv.recv().map_err(std::io::Error::other)?
    }
}
impl Drop for Learning {
    fn drop(&mut self) {
        let _ = self.sender.send(Event::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn usage_gate(path: &Path) -> std::io::Result<fs::File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}
fn gate_generation(mut gate: &fs::File) -> Vec<u8> {
    use std::io::{Read, Seek};
    let mut bytes = Vec::new();
    if gate.rewind().is_ok() {
        let _ = gate.take(64).read_to_end(&mut bytes);
    }
    bytes
}
fn clear_usage(path: &Path, gate: &mut fs::File) -> std::io::Result<()> {
    use std::io::{Seek, Write};
    // Rotate before removing the data, while holding the same OS lock used
    // by writers. A host with an unsaved selection also observes this clear.
    gate.rewind()?;
    gate.set_len(0)?;
    gate.write_all(uuid::Uuid::new_v4().to_string().as_bytes())?;
    gate.flush()?;
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn stamp(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}
fn save(path: &Path, store: &UsageSnapshot) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&temp, serde_json::to_vec(store)?)?;
    // Atomic replacement permits concurrent read-only diagnostics.
    if let Err(error) = blueberry_core::replace_file(&temp, path) {
        let _ = fs::remove_file(temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_window_matches_full_sort_including_learned_and_unicode_results() {
        let names = [
            "Git",
            "git-gui",
            "gti",
            "github",
            "GIT-SHELL",
            "Get-Item",
            "工具",
            "Git中文",
        ];
        let mut history = UsageSnapshot::default();
        let project = Path::new("project");
        history.record("command:github", project, now());
        for prefix in ["", "g", "gi", "git", "gti", "工具", "中"] {
            for limit in [0, 1, 3, 100] {
                for usage in [None, Some(&history)] {
                    let indices =
                        command_window(names.into_iter(), prefix, true, usage, project, limit);
                    let mut all: Vec<_> = names
                        .iter()
                        .map(|&name| Candidate {
                            label: name.into(),
                            id: format!("command:{name}"),
                            kind: crate::model::CandidateKind::Command,
                            ..Default::default()
                        })
                        .collect();
                    sort(&mut all, prefix, true, usage, project, limit);
                    assert_eq!(
                        indices.iter().map(|&i| names[i]).collect::<Vec<_>>(),
                        all.iter().map(|c| c.label.as_str()).collect::<Vec<_>>()
                    );
                }
            }
        }
    }

    #[test]
    fn match_quality_dominates_frequency_and_typos_are_explicit_candidates() {
        assert_eq!(match_class("git", "gti", true), Some(3));
        assert_eq!(match_class("Get-ChildItem", "gci", true), Some(2));
        assert_eq!(match_class("git", "gti", false), None);
        let mut flags = vec![
            Candidate {
                label: "-c".into(),
                kind: crate::model::CandidateKind::Option,
                ..Default::default()
            },
            Candidate {
                label: "-C".into(),
                kind: crate::model::CandidateKind::Option,
                ..Default::default()
            },
        ];
        sort(&mut flags, "-C", true, None, Path::new("."), 10);
        assert_eq!(flags[0].label, "-C");
        let mut data = UsageSnapshot::default();
        data.record("git-gui", Path::new("project"), now());
        let mut values = vec![
            Candidate {
                label: "git-gui".into(),
                ..Default::default()
            },
            Candidate {
                label: "git".into(),
                ..Default::default()
            },
        ];
        sort(
            &mut values,
            "git",
            true,
            Some(&data),
            Path::new("project"),
            100,
        );
        assert_eq!(values[0].label, "git");
    }
    #[test]
    fn persisted_statistics_contain_only_hashes_counts_and_times() {
        let mut store = UsageSnapshot::default();
        store.record("private-branch", Path::new("C:/private/project"), 100);
        let text = serde_json::to_string(&store).unwrap();
        assert!(!text.contains("private"));
        store.prune(RETENTION_SECONDS + 101);
        assert!(store.entries.is_empty());
    }

    #[test]
    fn an_existing_session_observes_an_external_clear_at_the_next_prompt() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("usage.json");
        let mut previous = UsageSnapshot::default();
        previous.record("old-choice", directory.path(), now());
        save(&path, &previous).unwrap();
        let active = Learning::new(path.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while active.snapshot().entries.is_empty() {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        Learning::new(path.clone()).clear().unwrap();
        active.refresh();
        while !active.snapshot().entries.is_empty() {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        drop(active);
        assert!(!path.exists());
    }

    #[test]
    fn external_clear_does_not_resurrect_an_unflushed_selection() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("usage.json");
        let active = Learning::new(path.clone());
        active.accepted("unsaved-choice", directory.path());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while active.snapshot().entries.is_empty() {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(
            !path.exists(),
            "fixture must exercise an unflushed selection"
        );
        Learning::new(path.clone()).clear().unwrap();
        drop(active); // Stop must check the clear generation before flushing.
        assert!(!path.exists());
    }

    #[test]
    fn clearing_reports_an_unwritable_statistics_location() {
        let directory = tempfile::tempdir().unwrap();
        let parent = directory.path().join("not-a-directory");
        fs::write(&parent, "fixture").unwrap();
        assert!(Learning::new(parent.join("usage.json")).clear().is_err());
    }

    #[test]
    fn acknowledged_selections_flush_on_exit_and_clear_is_durable() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("usage.json");
        {
            let learning = Learning::new(path.clone());
            learning.accepted("branch:private", Path::new("private-project"));
        }
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("private"));
        let data: UsageSnapshot = serde_json::from_str(&text).unwrap();
        assert_eq!(data.entries.len(), 1);
        {
            let learning = Learning::new(path.clone());
            learning.clear().unwrap();
        }
        assert!(!path.exists());
    }
}
