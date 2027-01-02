//! Bounded, cancellable process capture shared by help learning and tools UI.
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub const OUTPUT_LIMIT: usize = 256 * 1024;

// A ROS participant can still be inside a synchronous middleware constructor
// when it receives EOF. Let it reach its shutdown hooks within the existing
// process budget. This applies only to cooperating, private-stdin observers.
fn observer_shutdown_deadline(cancelled_at: Instant, deadline: Instant) -> Instant {
    deadline.min(cancelled_at + Duration::from_millis(500))
}

#[derive(Debug)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub fn capture(
    target: &Path,
    args: &[String],
    cwd: &Path,
    cancelled: &AtomicBool,
) -> Result<Output, String> {
    let mut command = Command::new(target);
    command.args(args).current_dir(cwd);
    capture_inner(command, cancelled, false, None)
}

/// Preserve the caller's explicit working directory and environment policy.
/// The same deadline, byte budget and cancellation apply to all adapters.
pub fn capture_command(command: Command, cancelled: &AtomicBool) -> Result<Output, String> {
    capture_inner(command, cancelled, true, None)
}

/// A cooperating observer owns resources which need an explicit shutdown.
/// The parent writes no data. Closing its private stdin notifies the child
/// of cancellation, including when the parent itself exits. Only check
/// for a blocked participant constructor if normal EOF cleanup runs out.
#[cfg(unix)]
pub fn capture_observer(
    command: Command,
    cancelled: &AtomicBool,
    joining: impl Fn() -> bool,
) -> Result<Output, String> {
    capture_inner(command, cancelled, true, Some(&joining))
}

fn capture_inner(
    mut command: Command,
    cancelled: &AtomicBool,
    check_status: bool,
    joining: Option<&dyn Fn() -> bool>,
) -> Result<Output, String> {
    if cancelled.load(Ordering::Relaxed) {
        return Err("查询已取消".into());
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    command
        .stdin(if joining.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("AWS_PAGER", "")
        .env("AZURE_CORE_ONLY_SHOW_ERRORS", "true")
        .env("CLOUDSDK_CORE_DISABLE_PROMPTS", "1")
        .env("DOTNET_SKIP_FIRST_TIME_EXPERIENCE", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000004);
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let job = match Job::attach(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    if cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline {
        let _ = child.kill();
        let _ = child.wait();
        return Err(if cancelled.load(Ordering::Relaxed) {
            "查询已取消"
        } else {
            "查询超过 2 秒"
        }
        .into());
    }
    #[cfg(windows)]
    if let Err(error) = resume_child(child.id()) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    let streams = [
        Box::new(child.stdout.take().expect("piped stdout")) as Box<dyn Read + Send>,
        Box::new(child.stderr.take().expect("piped stderr")),
    ];
    let mut readers = Vec::new();
    for (index, mut stream) in streams.into_iter().enumerate() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        let _ = tx.send((index, Ok(Vec::new())));
                        break;
                    }
                    Ok(n) => {
                        if tx.send((index, Ok(buffer[..n].to_vec()))).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send((index, Err(error.to_string())));
                        break;
                    }
                }
            }
        }));
    }
    drop(tx);
    let result = (|| {
        let mut output = Output {
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let mut closed = 0;
        loop {
            if cancelled.load(Ordering::Relaxed) {
                // Only an observer has a piped stdin. Never wait on the
                // editor thread or extend the original two-second bound.
                // Ignore all output as soon as cancellation is requested.
                if let Some(input) = child.stdin.take() {
                    drop(input);
                    let mut until = observer_shutdown_deadline(Instant::now(), deadline);
                    while matches!(child.try_wait(), Ok(None)) {
                        let now = Instant::now();
                        if now >= until {
                            // A synchronous join can still hold middleware
                            // resources. Probe once, without resetting time.
                            if now >= deadline || !joining.is_some_and(|probe| probe()) {
                                break;
                            }
                            until = deadline;
                        }
                        std::thread::sleep(
                            Duration::from_millis(5)
                                .min(until.saturating_duration_since(Instant::now())),
                        );
                    }
                }
                return Err("查询已取消".into());
            }
            if Instant::now() >= deadline {
                return Err("查询超过 2 秒".into());
            }
            match rx.recv_timeout(Duration::from_millis(5)) {
                Ok((index, chunk)) => {
                    let chunk = chunk?;
                    if chunk.is_empty() {
                        closed += 1;
                    }
                    if output.stdout.len() + output.stderr.len() + chunk.len() > OUTPUT_LIMIT {
                        return Err("查询输出超过 256 KiB".into());
                    }
                    if index == 0 {
                        output.stdout.extend(chunk);
                    } else {
                        output.stderr.extend(chunk);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) if closed != 2 => {
                    return Err("查询输出读取中断".into());
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
            if closed == 2
                && let Some(status) = child.try_wait().map_err(|e| e.to_string())?
            {
                if check_status && !status.success() {
                    return Err("查询退出异常".into());
                }
                return Ok(output);
            }
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    #[cfg(windows)]
    drop(job);
    drop(rx);
    // Windows Job termination closes inherited pipe handles as well.
    #[cfg(windows)]
    for reader in readers {
        let _ = reader.join();
    }
    result
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn observer_cleanup_fits_a_late_join_but_never_extends_the_capture_deadline() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(2);
        let early = start + Duration::from_millis(120);
        let until = observer_shutdown_deadline(early, deadline);
        // A real Humble participant needed 332 ms after cancellation.
        assert!(until >= early + Duration::from_millis(332));
        assert!(until <= early + Duration::from_millis(500));
        assert_eq!(
            observer_shutdown_deadline(start + Duration::from_millis(1900), deadline),
            deadline
        );
        assert_eq!(observer_shutdown_deadline(deadline, deadline), deadline);
    }

    #[test]
    fn cancelled_observer_can_release_resources_but_cannot_return_a_result() {
        for cooperative in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut command = Command::new("/bin/sh");
            // No subprocess can outlive this fixture. The second command
            // deliberately ignores EOF and must be stopped by the parent.
            command
                .current_dir(dir.path())
                .arg("-c")
                .arg(if cooperative {
                    ": > ready; read -r line || { echo stale; : > cleaned; }"
                } else {
                    ": > ready; exec /bin/sleep 12"
                });
            let stop = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let worker = scope.spawn(|| capture_observer(command, &stop, || false));
                let deadline = Instant::now() + Duration::from_secs(1);
                while !dir.path().join("ready").exists() {
                    assert!(Instant::now() < deadline, "observer did not start");
                    std::thread::sleep(Duration::from_millis(5));
                }
                let now = Instant::now();
                stop.store(true, Ordering::Release);
                assert_eq!(worker.join().unwrap().unwrap_err(), "查询已取消");
                assert!(now.elapsed() < Duration::from_secs(1));
                assert_eq!(dir.path().join("cleaned").exists(), cooperative);
            });
        }
    }

    #[test]
    fn a_cancelled_join_can_finish_once_but_must_not_publish_its_result() {
        let dir = tempfile::tempdir().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .current_dir(dir.path())
            .arg("-c")
            .arg(": > ready; read -r line || { /bin/sleep 0.70; echo stale; : > cleaned; }");
        let stop = AtomicBool::new(false);
        let probed = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                capture_observer(command, &stop, || {
                    assert!(!probed.swap(true, Ordering::Relaxed));
                    true
                })
            });
            let deadline = Instant::now() + Duration::from_secs(1);
            while !dir.path().join("ready").exists() {
                assert!(Instant::now() < deadline, "observer did not start");
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Release);
            assert_eq!(worker.join().unwrap().unwrap_err(), "查询已取消");
        });
        assert!(probed.load(Ordering::Relaxed));
        assert!(dir.path().join("cleaned").exists());
    }

    #[test]
    fn live_query_stops_on_cancel_timeout_and_unsuccessful_exit() {
        let sleep = || {
            let mut child = Command::new("/bin/sleep");
            child.arg("12");
            child
        };
        let stop = AtomicBool::new(false);
        assert!(capture_command(Command::new("/bin/false"), &stop).is_err());
        assert_eq!(
            capture_command(sleep(), &stop).unwrap_err(),
            "查询超过 2 秒"
        );
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(60));
                stop.store(true, Ordering::Release);
            });
            assert_eq!(capture_command(sleep(), &stop).unwrap_err(), "查询已取消");
        });
    }
}

#[cfg(windows)]
fn resume_child(process_id: u32) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::*,
        System::{Diagnostics::ToolHelp::*, Threading::*},
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of_val(&entry) as u32;
        let mut found = Thread32First(snapshot, &mut entry);
        let mut resumed = false;
        while found != 0 {
            if entry.th32OwnerProcessID == process_id {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    resumed = ResumeThread(thread) != u32::MAX;
                    CloseHandle(thread);
                }
                break;
            }
            found = Thread32Next(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        if resumed {
            Ok(())
        } else {
            Err("无法恢复帮助进程".into())
        }
    }
}
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Job {
    fn attach(child: &std::process::Child) -> Result<Self, String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let job = Self(handle);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as _,
                std::mem::size_of_val(&info) as u32,
            ) == 0
                || AssignProcessToJobObject(handle, child.as_raw_handle() as _) == 0
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(job)
        }
    }
}
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
