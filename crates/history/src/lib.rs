//! Local opt-in journal. Only the editor can confirm an accepted line and
//! its status. All disk access happens on the writer thread or the history CLI.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 2000;
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub line: String,
    pub cwd: PathBuf,
    pub project: PathBuf,
    pub session: String,
    pub timestamp: u64,
    pub success: Option<bool>,
}
pub fn project(cwd: &Path) -> PathBuf {
    cwd.ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(cwd)
        .to_owned()
}

/// Conservative exclusion list. It cannot detect all possible secrets. The
/// opt-in and leading-space escape hatch are independent of this heuristic.
pub fn eligible(line: &str) -> bool {
    if line.is_empty()
        || line.len() > 4096
        || line.starts_with(char::is_whitespace)
        || line.chars().any(char::is_control)
    {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    let sensitive = [
        "password",
        "passwd",
        "passphrase",
        "token",
        "secret",
        "api-key",
        "api_key",
        "apikey",
        "credential",
        "authorization",
        "bearer ",
        "private-key",
        "private_key",
        "access_key",
        "connectionstring",
        "--auth",
        "--user ",
        "--header",
        "--cookie",
        " -h ",
        " -u ",
        " -p ",
        "login ",
        "-asplaintext",
        "ghp_",
        "github_pat_",
        "sk-",
        "akia",
        "-----begin",
        "$env:",
        "${env:",
    ]
    .iter()
    .any(|w| lower.contains(w));
    !(sensitive || line.contains("://") && line.contains('@'))
}

pub fn read(path: &Path) -> io::Result<Vec<Entry>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    if file.metadata()?.len() > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "history size limit exceeded",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    let mut entries: Vec<Entry> = serde_json::from_slice(&bytes)?;
    entries.retain(|e| eligible(&e.line));
    Ok(entries)
}

fn append(path: &Path, entry: Entry, limit: usize) -> io::Result<()> {
    if !eligible(&entry.line) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let lock = opts.open(path.with_extension("lock"))?;
    lock.try_lock()?;
    let mut entries = read(path)?;
    entries.push(entry);
    let keep = limit.min(MAX_ENTRIES);
    entries.drain(..entries.len().saturating_sub(keep));
    let mut bytes = serde_json::to_vec(&entries)?;
    while bytes.len() as u64 > MAX_BYTES {
        entries.drain(..entries.len().div_ceil(4));
        bytes = serde_json::to_vec(&entries)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = opts.create_new(true).open(&temporary)?;
    let result = (|| {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        blueberry_core::replace_file(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

type Record = (String, PathBuf, Option<bool>);
pub struct Journal {
    tx: Option<mpsc::SyncSender<Record>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Journal {
    pub fn start(path: PathBuf, session: String, limit: usize) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Record>(32);
        let worker = thread::spawn(move || {
            for (line, cwd, success) in rx {
                let entry = Entry {
                    line,
                    project: project(&cwd),
                    cwd,
                    session: session.clone(),
                    timestamp: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs(),
                    success,
                };
                if let Err(err) = append(&path, entry, limit) {
                    eprintln!("Blueberry 未写入本地历史记录 ({err})");
                }
            }
        });
        Self {
            tx: Some(tx),
            worker: Some(worker),
        }
    }
    pub fn accepted(&self, line: &str, cwd: &Path, success: Option<bool>) {
        if eligible(line)
            && let Some(tx) = &self.tx
        {
            let _ = tx.try_send((line.to_owned(), cwd.to_owned(), success));
        }
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_private_project_journal() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("history.json");
        fs::create_dir(temp.path().join(".git")).unwrap();
        let journal = Journal::start(file.clone(), "demo".into(), 2);
        for line in [
            "abc",
            "git status",
            "git log",
            " git secret",
            "curl -H 'Authorization: Bearer value'",
            "foo --token=123",
            "npm config set _authToken=secret",
            "git\nadd",
            "https://user:pw@foo/",
        ] {
            journal.accepted(line, &temp.path().join("src"), Some(true));
        }
        drop(journal);
        let entries = read(&file).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].line, "git status");
        assert_eq!(entries[1].project, temp.path());
        assert_eq!(entries[1].success, Some(true));
    }
    #[test]
    fn corrupted_journal_is_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("history.json");
        fs::write(&file, "broken").unwrap();
        let journal = Journal::start(file.clone(), "test".into(), 2);
        journal.accepted("git log", temp.path(), None);
        drop(journal);
        assert_eq!(fs::read(&file).unwrap(), b"broken");
    }
}
