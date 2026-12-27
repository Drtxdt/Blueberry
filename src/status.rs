//! Small session diagnostics written away from the input and query path.
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread,
};

// An exit code cannot identify a particular exception or prove that the
// interrupted command did nothing. Never replay or print the last input.
pub const CLR_EXCEPTION_EXIT: u32 = 0xe0434352;

pub fn clr_exit_notice(english: bool) -> &'static str {
    if english {
        "PowerShell exited with 0xE0434352 (possible .NET exception). No commands were replayed. Open the same launcher again. Check the last command's effects before retrying."
    } else {
        "PowerShell 以 0xE0434352 退出，可能遇到了 .NET 异常。未重放命令。请从原入口打开新会话，重试前先检查上一条命令是否已经生效。"
    }
}

pub fn interrupt_check(english: bool) -> &'static str {
    if english {
        "If this followed Ctrl+C in a native program, compare the ObjectDisposedException stack with PowerShell #28299. The exit code alone cannot identify the cause."
    } else {
        "若在按 Ctrl+C 中断外部程序后退出，可将 ObjectDisposedException 异常栈与 PowerShell #28299 对照。仅凭退出码无法确定原因。"
    }
}

#[derive(Default)]
struct Pending {
    value: Option<(Value, bool)>,
    stop: bool,
}
pub struct StatusWriter(
    Arc<(Mutex<Pending>, Condvar)>,
    Option<thread::JoinHandle<()>>,
);
impl StatusWriter {
    pub fn new(path: PathBuf) -> Self {
        let shared = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker = shared.clone();
        let thread = thread::spawn(move || {
            loop {
                let (value, terminal) = {
                    let (lock, wake) = &*worker;
                    let mut pending = lock.lock().unwrap();
                    while pending.value.is_none() && !pending.stop {
                        pending = wake.wait(pending).unwrap();
                    }
                    if pending.stop {
                        return;
                    }
                    pending.value.take().unwrap()
                };
                if let Ok(bytes) = serde_json::to_vec(&value) {
                    let temporary = path.with_extension("tmp");
                    #[cfg(windows)]
                    if !publish_windows_status(&worker, &temporary, &path, &bytes) {
                        return;
                    }
                    #[cfg(not(windows))]
                    if std::fs::write(&temporary, bytes).is_ok() {
                        let _ = crate::engine::replace_file(&temporary, &path);
                    }
                }
                if terminal {
                    return;
                }
            }
        });
        Self(shared, Some(thread))
    }
    pub fn update(&self, value: Value) {
        self.enqueue(value, false);
    }

    /// On a confirmed shell crash, publish the exit code before the supervisor
    /// leaves. Ordinary edits and normal shutdown retain their nonblocking path.
    #[cfg(windows)]
    pub fn finish(mut self, value: Value) {
        self.enqueue(value, true);
        self.join();
    }

    fn join(&mut self) {
        if let Some(thread) = self.1.take() {
            let _ = thread.join();
        }
    }

    fn enqueue(&self, value: Value, terminal: bool) {
        #[cfg(windows)]
        let value = {
            let mut value = value;
            value["conpty"] = crate::conpty::loaded_identity();
            value
        };
        self.0.0.lock().unwrap().value = Some((value, terminal));
        self.0.1.notify_one();
    }
}

#[cfg(windows)]
fn publish_windows_status(
    shared: &(Mutex<Pending>, Condvar),
    temporary: &std::path::Path,
    path: &std::path::Path,
    bytes: &[u8],
) -> bool {
    use std::time::{Duration, Instant};
    // A reader can hold either file. This can be the last status change
    // in the session, so retry a failed staging write as well as the rename.
    // Wait only on the writer thread. Newer state and shutdown wake it early.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut delay = Duration::from_millis(10);
    let mut staged = false;
    loop {
        let result = (|| {
            if !staged {
                std::fs::write(temporary, bytes)?;
                staged = true;
            }
            crate::engine::replace_file(temporary, path)
        })();
        match result {
            Ok(()) => return true,
            Err(error) if matches!(error.raw_os_error(), Some(5 | 32 | 33)) => {}
            Err(_) => return true,
        }
        let (lock, wake) = shared;
        let pending = lock.lock().unwrap();
        if pending.stop {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if pending.value.is_some() || remaining.is_zero() {
            return true;
        }
        let (pending, _) = wake.wait_timeout(pending, remaining.min(delay)).unwrap();
        delay = (delay * 2).min(Duration::from_millis(200));
        if pending.stop {
            return false;
        }
        if pending.value.is_some() {
            return true;
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::windows::fs::OpenOptionsExt,
        time::{Duration, Instant},
    };

    fn wait_value(path: &std::path::Path, expected: u64) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|value| value["value"] == expected)
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "status {} never reached {expected}",
                path.display()
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_busy_temporary_file_does_not_drop_the_last_status() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("adapter.json");
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, b"held by another reader").unwrap();
        let blocker = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&temporary)
            .unwrap();
        let writer = StatusWriter::new(path.clone());
        writer.update(serde_json::json!({"value":1}));
        // Wait for the writer to pick up the only notification before releasing
        // the handle. No later session event will prompt another publication.
        let deadline = Instant::now() + Duration::from_secs(3);
        while writer.0.0.lock().unwrap().value.is_some() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(100));
        assert!(!path.exists());
        drop(blocker);
        wait_value(&path, 1);
    }

    #[test]
    fn status_is_published_after_a_temporary_windows_handle_releases() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("adapter.json");
        fs::write(&path, br#"{"value":0}"#).unwrap();
        let blocker = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&path)
            .unwrap();
        let writer = StatusWriter::new(path.clone());
        writer.update(serde_json::json!({"value":1}));
        wait_value(&path.with_extension("tmp"), 1);
        // Readers can hold the previous version through an entire scan.
        thread::sleep(Duration::from_millis(700));
        wait_value(&path, 0);
        drop(blocker);
        wait_value(&path, 1);
    }

    #[test]
    fn final_status_supersedes_queued_disconnect_before_returning() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("adapter.json");
        let writer = StatusWriter::new(path.clone());
        writer.update(serde_json::json!({"value":1}));
        writer.finish(serde_json::json!({"value":2}));
        let published: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(published["value"], 2);
    }

    #[test]
    fn a_newer_status_supersedes_a_blocked_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("adapter.json");
        fs::write(&path, br#"{"value":0}"#).unwrap();
        let blocker = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&path)
            .unwrap();
        let writer = StatusWriter::new(path.clone());
        writer.update(serde_json::json!({"value":1}));
        wait_value(&path.with_extension("tmp"), 1);
        writer.update(serde_json::json!({"value":2}));
        wait_value(&path.with_extension("tmp"), 2);
        drop(blocker);
        wait_value(&path, 2);
    }
}
impl Drop for StatusWriter {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().stop = true;
        self.0.1.notify_one();
        self.join();
    }
}
