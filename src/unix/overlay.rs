//! Bash and Fish share private FIFOs in the same user-only
//! directory as the editor socket. An edit is a one-way notification, never
//! a wait on a filesystem provider. The editor alone can commit a preview.
use super::*;
use nix::{
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::stat::Mode,
    unistd::{mkfifo, tcgetpgrp},
};
use std::{
    fs::{self, File},
    io::Read,
    os::fd::AsFd,
};

use std::sync::atomic::AtomicU32;

/// Linux can report that the terminal was read without copying any input.
/// A notification asks *our own foreground shell* to take a snapshot. This
/// preserves native insertion, paste, cursor motion and undo coalescing.
/// SIGURG is ignored by default. Fish chooses the repaint fallback when the
/// user has already registered a handler. No timer runs while idle.
#[cfg(target_os = "linux")]
pub(super) fn notifications(child: Arc<AtomicU32>) -> Option<Arc<AtomicU64>> {
    use nix::sys::{
        inotify::{AddWatchFlags, InitFlags, Inotify},
        signal::{Signal, kill},
    };
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return None;
    }
    let changes = Inotify::init(InitFlags::IN_CLOEXEC | InitFlags::IN_NONBLOCK).ok()?;
    changes
        .add_watch("/proc/self/fd/0", AddWatchFlags::IN_ACCESS)
        .ok()?;
    let active = Arc::new(AtomicU64::new(0));
    let armed = active.clone();
    std::thread::Builder::new()
        .name("blueberry-fish-input".into())
        .spawn(move || {
            let mut pollers = [PollFd::new(changes.as_fd(), PollFlags::POLLIN)];
            loop {
                match poll(&mut pollers, PollTimeout::NONE) {
                    Err(nix::errno::Errno::EINTR) => continue,
                    Err(_) => break,
                    Ok(_) => {}
                }
                let epoch = armed.load(Ordering::Acquire);
                if changes.read_events().is_err() || epoch & 1 == 0 {
                    continue;
                }
                let id = child.load(Ordering::Acquire);
                if id < 2 {
                    continue;
                }
                // Only wake an idle foreground editor. In particular a Fish 3
                // key binding can be in the middle of a non-restarting write
                // when the terminal reports an access. Wait for it to finish.
                let status = format!("/proc/{id}/stat");
                // A prompt repaint can swallow a signal. Retry only until
                // this edit is acknowledged or a control action cancels it.
                let mut sent = 0;
                for cycle in 0..64 {
                    std::thread::sleep(Duration::from_millis(1));
                    if child.load(Ordering::Acquire) != id || armed.load(Ordering::Acquire) != epoch
                    {
                        break;
                    }
                    if cycle < 63 && changes.read_events().is_ok() {
                        continue;
                    }
                    if sent > 0 && cycle < 8 || sent > 1 && cycle < 30 {
                        continue;
                    }
                    let Ok(info) = fs::read_to_string(&status) else {
                        break;
                    };
                    if !info
                        .rsplit_once(") ")
                        .is_some_and(|(_, s)| s.starts_with("S "))
                    {
                        continue;
                    }
                    if let Ok(group) = tcgetpgrp(std::io::stdin())
                        && group.as_raw() == id as i32
                        && armed.load(Ordering::Acquire) == epoch
                    {
                        if kill(group, Signal::SIGURG).is_err() {
                            break;
                        }
                        sent += 1;
                        if sent == 3 {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
        })
        .ok()?;
    Some(active)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn notifications(_: Arc<AtomicU32>) -> Option<Arc<AtomicU64>> {
    None
}

pub(super) struct Link {
    notify: Option<Arc<AtomicU64>>,
    request: PathBuf,
    reply: PathBuf,
    reader: BufReader<File>,
    writer: File,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.request);
        let _ = fs::remove_file(&self.reply);
    }
}

#[derive(Default)]
struct Overlay {
    owner: i32,
    rows: u16,
    size: (u16, u16),
    snapshot: String,
    edit: String,
}

impl Overlay {
    fn foreground(&self, tty: &File) -> bool {
        self.owner > 0 && tcgetpgrp(tty).is_ok_and(|p| p.as_raw() == self.owner)
    }

    fn draw(&mut self, tty: &mut File, frame: &str) -> Result<()> {
        let previous = std::mem::take(&mut self.rows);
        self.edit.clear();
        if !self.foreground(tty) {
            return Ok(());
        }
        let mut display = String::new();
        if previous > 0 {
            display.push_str("\x1b7");
            display.push_str(&"\x1b[1B\x1b[1G\x1b[2K".repeat(previous.into()));
            display.push_str("\x1b8");
        }
        let fields: Vec<_> = frame.splitn(5, '\t').collect();
        if let ["list", point, line, height, content] = fields.as_slice() {
            self.edit = format!("edit\t{point}\t{line}");
            self.rows = height.parse()?;
            display.push_str(content);
        }
        tty.write_all(display.as_bytes())?;
        Ok(())
    }
}

impl Link {
    pub fn new(dir: &Path, notify: Option<Arc<AtomicU64>>) -> Result<Self> {
        let request = dir.join("overlay.in");
        let reply = dir.join("overlay.out");
        let open = |path: &Path| -> Result<File> {
            mkfifo(path, Mode::S_IRUSR | Mode::S_IWUSR)?;
            Ok(File::options().read(true).write(true).open(path)?)
        };
        Ok(Self {
            notify,
            reader: BufReader::new(open(&request)?),
            writer: open(&reply)?,
            request,
            reply,
        })
    }

    pub fn run(mut self, engine: Arc<Engine>) -> Result<()> {
        let (mut send, service) = UnixStream::pair()?;
        send.set_write_timeout(Some(Duration::from_millis(32)))?;
        let mut replies = BufReader::new(send.try_clone()?);
        std::thread::spawn(move || {
            let _ = engine.serve(service);
        });
        let mut tty = File::options().write(true).open("/dev/tty")?;
        let mut view = Overlay::default();
        let mut packet = Vec::new();
        let mut response = String::new();
        let mut revision = 0_u64;
        let mut navigating = false;
        let mut navigation_token = String::new();
        loop {
            // Prefer a newer edit, cancellation or pre-exec barrier even if
            // an older provider finished in the same poll interval.
            if navigating {
                // Navigation operates on the already rendered rows. Keep the
                // editor at this key until the preview matches the highlight,
                // even for Down and Tab in a single terminal write.
                ensure!(read_line(&mut replies, &mut response)?, "editor closed");
            } else if self.reader.buffer().is_empty() && replies.buffer().is_empty() {
                let mut fds = [
                    PollFd::new(self.reader.get_ref().as_fd(), PollFlags::POLLIN),
                    PollFd::new(replies.get_ref().as_fd(), PollFlags::POLLIN),
                ];
                match poll(&mut fds, PollTimeout::NONE) {
                    Err(nix::errno::Errno::EINTR) => continue,
                    result => result?,
                };
                if fds[0].revents().is_none_or(|r| r.is_empty())
                    && !read_line(&mut replies, &mut response)?
                {
                    anyhow::bail!("editor closed");
                }
            } else if self.reader.buffer().is_empty() {
                ensure!(read_line(&mut replies, &mut response)?, "editor closed");
            }
            if !response.is_empty() {
                if let Some((id, frame)) = response.split_once('\t')
                    && id.parse::<u64>()? == revision
                {
                    view.draw(&mut tty, frame)?;
                    if navigating {
                        write!(self.writer, "{navigation_token}handled\0")?;
                        navigating = false;
                    }
                }
                response.clear();
                continue;
            }
            packet.clear();
            (&mut self.reader).take(131072).read_until(0, &mut packet)?;
            ensure!(packet.pop() == Some(0), "invalid editor packet");
            let Ok(line) = std::str::from_utf8(&packet) else {
                continue;
            };
            let (token, line) = if let Some(packet) = line.strip_prefix("readline\t") {
                let Some((id, payload)) = packet.split_once('\t') else {
                    continue;
                };
                if id.parse::<u64>().is_err() {
                    continue;
                }
                (&packet[..=id.len()], payload)
            } else {
                ("", line)
            };
            let (action, data) = line.split_once('\t').unwrap_or((line, ""));
            if matches!(action, "auto" | "clear" | "seen")
                && let Some(active) = &self.notify
            {
                active.fetch_add(2, Ordering::AcqRel);
            }
            if action == "seen" {
                continue;
            }
            revision += 1;
            let valid = !data.chars().any(|c| c.is_control() && c != '\t');
            match action {
                "listen" => {
                    if let Some(active) = &self.notify {
                        active.fetch_or(1, Ordering::AcqRel);
                    }
                }
                "pause" => {
                    if let Some(active) = &self.notify {
                        active.fetch_and(!1, Ordering::AcqRel);
                    }
                }
                "env" | "shell" if valid => writeln!(send, "{line}")?,
                "auto" if valid => {
                    let mut args = data.splitn(4, '\t');
                    view.owner = args.next().unwrap_or("").parse().unwrap_or_default();
                    let cols = args.next().unwrap_or("80");
                    let rows = args.next().unwrap_or("24");
                    let snapshot = args.next().unwrap_or("");
                    if !matches!(snapshot.split('\t').collect::<Vec<_>>().as_slice(),
                        [point, dir, text] if point.parse::<usize>().is_ok() && dir.starts_with('/') && !text.is_empty() && text.len() <= 32768)
                    {
                        view.draw(&mut tty, "")?;
                        continue;
                    }
                    let size = (cols.parse().unwrap_or(80), rows.parse().unwrap_or(24));
                    if view.rows > 0 && view.snapshot == snapshot && view.size == size {
                        // An access notification for the navigation key
                        // itself must not rerank or reset this selection.
                        continue;
                    }
                    view.size = size;
                    if view.rows > 0 && view.snapshot != snapshot {
                        view.draw(&mut tty, "")?;
                    }
                    view.snapshot = snapshot.to_owned();
                    // Skip intermediate prefixes of fast input before doing
                    // provider work. Sleep only when an edit has arrived.
                    if !self.reader.buffer().is_empty()
                        || self
                            .notify
                            .as_ref()
                            .is_none_or(|n| n.load(Ordering::Acquire) & 1 == 0)
                            && poll(
                                &mut [PollFd::new(
                                    self.reader.get_ref().as_fd(),
                                    PollFlags::POLLIN,
                                )],
                                1_u8,
                            )? > 0
                    {
                        continue;
                    }
                    writeln!(send, "size\t{cols}\t{rows}\nauto\t{revision}\t{snapshot}")?;
                }
                "auto" | "clear" => view.draw(&mut tty, "")?,
                "prev" | "next" | "take" | "cancel" | "close" => {
                    if let Some(active) = &self.notify {
                        active.fetch_add(2, Ordering::AcqRel);
                    }
                    let visible = view.rows > 0 && view.snapshot == data && view.foreground(&tty);
                    if visible && matches!(action, "next" | "prev") {
                        writeln!(send, "{action}\t{revision}\t{data}")?;
                        navigation_token.clear();
                        navigation_token.push_str(token);
                        navigating = true;
                        continue;
                    }
                    let answer = if visible && action == "take" {
                        writeln!(send, "accepted\t{revision}\t{data}")?;
                        view.edit.clone()
                    } else if visible || action == "close" {
                        "handled".into()
                    } else {
                        "native".into()
                    };
                    view.draw(&mut tty, "")?;
                    write!(self.writer, "{token}{answer}\0")?;
                }
                _ => {}
            }
        }
    }
}
