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

pub(super) struct Link {
    request: PathBuf,
    reply: PathBuf,
    gate: Option<(PathBuf, File)>,
    reader: BufReader<File>,
    writer: File,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.request);
        let _ = fs::remove_file(&self.reply);
        if let Some((path, _)) = &self.gate {
            let _ = fs::remove_file(path);
        }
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

// Fish writes a header, its character offset and the input line with two
// native commandline calls. Require the final newline. An interrupted or
// multiline edit must clear the old preview, never publish a prefix.
fn fish_insert(data: &str) -> Option<String> {
    let (header, body) = data.split_once('\n')?;
    let (geometry, dir) = header.rsplit_once('\t')?;
    let (cursor, text) = body.strip_suffix('\n')?.split_once('\n')?;
    if geometry.split('\t').count() != 3
        || !dir.starts_with('/')
        || text.contains(['\n', '\t', '\r'])
        || cursor.parse::<usize>().ok()? > text.chars().count()
    {
        return None;
    }
    Some(format!("auto\t{geometry}\t{cursor}\t{dir}\t{text}"))
}

// A pasted line can be much longer than the editor accepts. Drain just
// that record, even if the delimiter is in a later FIFO write. A Fish
// action waits for a reply, so dropping malformed UTF-8 can hang the shell.
const PACKET_LIMIT: u64 = 131_072;

fn read_packet<'a>(
    reader: &mut impl BufRead,
    packet: &'a mut Vec<u8>,
) -> Result<(&'a str, &'a str)> {
    packet.clear();
    let n = reader.take(PACKET_LIMIT).read_until(0, packet)?;
    let complete = packet.last() == Some(&0);
    if complete {
        packet.pop();
    } else {
        ensure!(n as u64 == PACKET_LIMIT, "editor closed mid-packet");
        reader.skip_until(0)?;
    }
    let (header, valid) = match std::str::from_utf8(packet) {
        Ok(line) => (line, complete),
        Err(err) => (std::str::from_utf8(&packet[..err.valid_up_to()])?, false),
    };
    let (token, line) = if let Some(rest) = header.strip_prefix("readline\t") {
        let Some((id, payload)) = rest.split_once('\t') else {
            return Ok(("", "clear"));
        };
        if id.parse::<u64>().is_err() {
            return Ok(("", "clear"));
        }
        (&rest[..=id.len()], payload)
    } else {
        ("", header)
    };
    if valid {
        return Ok((token, line));
    }
    // Retain only the operation, never a partial snapshot or a partial
    // edit. With no snapshot, these actions clear the menu and fall back
    // to the native key. Notifications have no waiting caller.
    let rejected = match line.split_once('\t') {
        Some((op @ ("prev" | "next" | "take" | "cancel" | "close"), _)) => op,
        _ => "clear",
    };
    Ok((token, rejected))
}

fn more_input(tty: &File) -> bool {
    let mut fds = [PollFd::new(tty.as_fd(), PollFlags::POLLIN)];
    poll(&mut fds, PollTimeout::ZERO).is_ok_and(|n| n != 0)
        && fds[0]
            .revents()
            .is_some_and(|r| r.contains(PollFlags::POLLIN))
}

impl Link {
    pub fn new(dir: &Path, fish: bool) -> Result<Self> {
        let request = dir.join("overlay.in");
        let reply = dir.join("overlay.out");
        let gate = dir.join("overlay.pending");
        let open = |path: &Path| -> Result<File> {
            mkfifo(path, Mode::S_IRUSR | Mode::S_IWUSR)?;
            Ok(File::options().read(true).write(true).open(path)?)
        };
        Ok(Self {
            reader: BufReader::new(open(&request)?),
            writer: open(&reply)?,
            gate: if fish {
                let fd = open(&gate)?;
                Some((gate, fd))
            } else {
                None
            },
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
        let mut burst_end = false;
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
                    if frame == "refresh"
                        && !navigating
                        && !view.snapshot.is_empty()
                        && view.foreground(&tty)
                    {
                        writeln!(send, "auto\t{revision}\t{}", view.snapshot)?;
                        response.clear();
                        continue;
                    }
                    view.draw(&mut tty, frame)?;
                    if navigating {
                        write!(self.writer, "{navigation_token}handled\0")?;
                        navigating = false;
                    }
                }
                response.clear();
                continue;
            }
            let (token, line) = read_packet(&mut self.reader, &mut packet)?;
            if line.is_empty() {
                continue;
            }
            let normalized;
            let line = if let Some(data) = line.strip_prefix("fish\t") {
                // Skip the coalescing delay once Fish has drained the tty.
                // A pending key may also be a shortcut, so always process
                // the final valid snapshot if no replacement arrives.
                burst_end = !more_input(&tty);
                normalized = fish_insert(data);
                normalized.as_deref().unwrap_or("clear")
            } else {
                line
            };
            // Acknowledge only readiness, never read the terminal. This
            // channel is independent of editor actions and never waits
            // for completion providers. Batch back-to-back self-inserts.
            if line == "pending"
                && let Some((_, reply)) = &mut self.gate
            {
                let pending = more_input(&tty);
                burst_end = !pending;
                reply.write_all(if pending { b"1" } else { b"0" })?;
                continue;
            }
            let (action, data) = line.split_once('\t').unwrap_or((line, ""));
            let polled = std::mem::take(&mut burst_end);
            revision += 1;
            let valid = !data.chars().any(|c| c.is_control() && c != '\t');
            match action {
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
                        // A repaint after the navigation key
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
                        || (!polled
                            && edit_pending(self.reader.get_ref(), Duration::from_millis(1))?)
                    {
                        continue;
                    }
                    writeln!(send, "size\t{cols}\t{rows}\nauto\t{revision}\t{snapshot}")?;
                }
                "auto" | "clear" => view.draw(&mut tty, "")?,
                "prev" | "next" | "take" | "cancel" | "close" => {
                    let visible = !data.is_empty()
                        && view.rows > 0
                        && view.snapshot == data
                        && view.foreground(&tty);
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

#[cfg(test)]
mod tests {
    use super::{PACKET_LIMIT, fish_insert, read_packet};
    use std::io::BufReader;

    #[test]
    fn oversized_input_discards_one_delimited_record_without_losing_the_next_key() {
        let limit = PACKET_LIMIT as usize;
        for (size, expected) in [(limit, "auto"), (limit + 1, "clear"), (3 * limit, "clear")] {
            let mut source = b"auto\t".to_vec();
            source.resize(size - 1, b'a');
            source.extend_from_slice(b"\0next\t1\t/tmp\ta\0");
            let mut reader = BufReader::with_capacity(333, &source[..]);
            let mut packet = Vec::new();
            let (_, line) = read_packet(&mut reader, &mut packet).unwrap();
            assert_eq!(line.split('\t').next(), Some(expected));
            assert!(packet.len() <= limit);
            assert_eq!(
                read_packet(&mut reader, &mut packet).unwrap(),
                ("", "next\t1\t/tmp\ta")
            );
        }
    }

    #[test]
    fn damaged_requests_keep_only_the_reply_address_and_operation() {
        let mut packet = Vec::new();
        let mut source = b"fish\t3\xff\0take\t2\t/tmp\ta\xff\0readline\t8\tprev\t\xfe\0".as_slice();
        for expected in [("", "clear"), ("", "take"), ("8\t", "prev")] {
            assert_eq!(read_packet(&mut source, &mut packet).unwrap(), expected);
        }
        let oversized = format!("take\t1\t/tmp\t{}\0clear\0", "中".repeat(45_000));
        let mut source = oversized.as_bytes();
        assert_eq!(read_packet(&mut source, &mut packet).unwrap(), ("", "take"));
        assert_eq!(
            read_packet(&mut source, &mut packet).unwrap(),
            ("", "clear")
        );
    }

    #[test]
    fn fish_cursor_stays_in_characters_and_incomplete_edits_are_rejected() {
        let header = "123\t80\t23\t/项目 one\n";
        assert_eq!(
            fish_insert(&format!("{header}2\n中🫐tail\n")).as_deref(),
            Some("auto\t123\t80\t23\t2\t/项目 one\t中🫐tail")
        );
        for data in ["2\ncut", "2\nfirst\nsecond\n", "1\nx\ty\n", "bad\nx\n"] {
            assert!(fish_insert(&format!("{header}{data}")).is_none());
        }
        assert!(fish_insert("1\t2\t3\t/tmp\tbad\n0\nx\n").is_none());
        assert!(fish_insert("1\t2\t3\trelative\n0\nx\n").is_none());
        assert!(fish_insert("1\t2\t3\t/tmp\n3\n🫐\n").is_none());
    }
}
