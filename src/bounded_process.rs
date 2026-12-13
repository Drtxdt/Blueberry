pub(crate) use blueberry_providers::bounded_process::*;
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        path::Path,
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };
    fn run(script: &str) -> Result<Output, String> {
        let directory = tempfile::tempdir().unwrap();
        capture(
            &crate::pty::default_shell(),
            &[
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                script.into(),
            ],
            directory.path(),
            &AtomicBool::new(false),
        )
    }
    #[test]
    fn streams_remain_separate_and_share_one_output_budget() {
        let result =
            run("[Console]::Error.WriteLine('stderr'); [Console]::WriteLine('stdout'); exit 9")
                .unwrap();
        assert!(String::from_utf8_lossy(&result.stdout).contains("stdout"));
        assert!(String::from_utf8_lossy(&result.stderr).contains("stderr"));
        assert!(
            run("[Console]::Write('x'*150000); [Console]::Error.Write('y'*150000)")
                .unwrap_err()
                .contains("256")
        );
        assert!(
            run("while ($true) { [Console]::Write('x'*4096) }")
                .unwrap_err()
                .contains("256")
        );
    }
    #[test]
    fn cancellation_prevents_spawn_and_interrupts_running_capture() {
        let directory = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(true);
        assert!(
            capture(
                Path::new("nonexistent-test-program"),
                &[],
                directory.path(),
                &cancelled
            )
            .unwrap_err()
            .contains("取消")
        );
        cancelled.store(false, Ordering::Relaxed);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(150));
                cancelled.store(true, Ordering::Relaxed);
            });
            let start = Instant::now();
            let result = capture(
                &crate::pty::default_shell(),
                &[
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    "Start-Sleep -Seconds 15".into(),
                ],
                directory.path(),
                &cancelled,
            );
            assert!(result.unwrap_err().contains("取消"));
            assert!(start.elapsed() < Duration::from_secs(2));
        });
    }
    #[test]
    fn timeout_terminates_descendants() {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        };
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("child.pid");
        let script = format!(
            "$p = Start-Process -FilePath '{}' -ArgumentList '-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 30' -WindowStyle Hidden -PassThru; [IO.File]::WriteAllText('{}', [string]$p.Id); Start-Sleep -Seconds 15",
            crate::pty::default_shell().display(),
            pid_file.display()
        );
        assert!(run(&script).unwrap_err().contains("2 秒"));
        let pid: u32 = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let stopped = unsafe {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if handle.is_null() {
                    true
                } else {
                    let mut code = 259;
                    let success = GetExitCodeProcess(handle, &mut code) != 0;
                    CloseHandle(handle);
                    success && code != 259
                }
            };
            if stopped {
                break;
            }
            assert!(Instant::now() < deadline, "descendant survived the Job");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
