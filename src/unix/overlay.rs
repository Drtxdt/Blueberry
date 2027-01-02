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
    reader: BufReader<File>,
    writer: File,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.request);
        let _ = fs::remove_file(&self.reply);
    }
}

#[derive(Default, PartialEq, Eq)]
enum FirstFrame {
    #[default]
    Idle,
    Queued,
    Requested,
}

#[derive(Default)]
struct Overlay {
    owner: i32,
    rows: u16,
    size: (u16, u16),
    snapshot: String,
    edit: String,
    first: FirstFrame,
}

impl Overlay {
    fn foreground(&self, tty: &File) -> bool {
        self.owner > 0 && tcgetpgrp(tty).is_ok_and(|p| p.as_raw() == self.owner)
    }

    fn needs_reflow(&self, edit: &Edit<'_>) -> bool {
        (self.rows > 0 || self.first != FirstFrame::Idle)
            && self.owner == edit.owner
            && self.snapshot == edit.snapshot
            && self.size != edit.size
    }

    fn request_first(
        &mut self,
        send: &mut UnixStream,
        request: &mut Vec<u8>,
        revision: u64,
    ) -> Result<()> {
        // Wake the worker once for both records.
        let (cols, rows) = self.size;
        request.clear();
        writeln!(
            request,
            "size\t{cols}\t{rows}\nauto\t{revision}\t{}",
            self.snapshot
        )?;
        send.write_all(request)?;
        self.first = FirstFrame::Requested;
        Ok(())
    }

    fn draw(&mut self, tty: &mut File, frame: &str) -> Result<()> {
        self.first = FirstFrame::Idle;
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

// Both hooks send the foreground pid, terminal size and editable snapshot.
#[derive(Debug, PartialEq)]
struct Edit<'a> {
    owner: i32,
    size: (u16, u16),
    snapshot: &'a str,
}

fn parse_edit<'a>(data: &'a str, fish: bool, scratch: &'a mut String) -> Option<Edit<'a>> {
    // For a native Fish insert, the last write contains the dimensions,
    // directory and delimiter. Direct edits already use the worker format.
    let (header, buffer) = if fish {
        let (point, rest) = data.split_once('\n')?;
        let (line, trailer) = rest.split_once('\n')?;
        (trailer.strip_prefix("fish\t")?, Some((point, line)))
    } else {
        (data, None)
    };
    let mut fields = header.splitn(4, '\t');
    let owner = fields.next()?.parse().ok()?;
    let size = (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
    let body = fields.next()?;
    let (point, dir, line) = if let Some((point, line)) = buffer {
        (point, body, line)
    } else {
        let (point, rest) = body.split_once('\t')?;
        let (dir, line) = rest.split_once('\t')?;
        (point, dir, line)
    };
    // An interrupted edit must clear the old preview, never end the session.
    if owner <= 0
        || !dir.starts_with('/')
        || line.is_empty()
        || line.len() > 32768
        || dir.chars().chain(line.chars()).any(char::is_control)
        || point.parse::<usize>().ok()? > line.chars().count()
    {
        return None;
    }
    let snapshot = if fish {
        scratch.clear();
        scratch.push_str(point);
        scratch.push('\t');
        scratch.push_str(dir);
        scratch.push('\t');
        scratch.push_str(line);
        scratch.as_str()
    } else {
        body
    };
    Some(Edit {
        owner,
        size,
        snapshot,
    })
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
    pub fn new(dir: &Path) -> Result<Self> {
        let request = dir.join("overlay.in");
        let reply = dir.join("overlay.out");
        let open = |path: &Path| -> Result<File> {
            mkfifo(path, Mode::S_IRUSR | Mode::S_IWUSR)?;
            Ok(File::options().read(true).write(true).open(path)?)
        };
        Ok(Self {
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
        let mut normalized = String::new();
        let mut request = Vec::new();
        let mut response = String::new();
        let mut revision = 0_u64;
        let mut navigating = false;
        let mut navigation_token = String::new();
        loop {
            // Coalescing can end with just a resize or an empty delimiter.
            // Only a superseding action may discard the final edit.
            if view.first == FirstFrame::Queued
                && self.reader.buffer().is_empty()
                && !edit_pending(self.reader.get_ref(), Duration::ZERO)?
            {
                view.request_first(&mut send, &mut request, revision)?;
            }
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
            // Insert notifications start with Fish's numeric cursor.
            // Action names and Readline requests always start with a word.
            let (action, data) = if line.as_bytes()[0].is_ascii_digit() {
                ("fish", line)
            } else {
                line.split_once('\t').unwrap_or((line, ""))
            };
            // A resize is a request to lay out the current selection again.
            // It must not reopen a dismissed list, reset the highlighted row
            // or supersede an initial completion that hasn't arrived yet.
            if action == "resize" {
                if let Some(edit) = parse_edit(data, false, &mut normalized)
                    && view.needs_reflow(&edit)
                    && view.foreground(&tty)
                {
                    if view.first != FirstFrame::Idle {
                        // No selection exists yet. Reject any old-size reply
                        // and submit the final geometry once the burst ends.
                        revision += 1;
                        view.size = edit.size;
                        view.first = FirstFrame::Queued;
                        continue;
                    }
                    // Fish runs its mode prompt *before* clearing to the end
                    // of the screen. Give that native repaint one frame.
                    // An editor packet wakes us immediately, including Tab,
                    // cancellation or a second change of dimensions.
                    if self.reader.buffer().is_empty() {
                        edit_pending(self.reader.get_ref(), Duration::from_millis(16))?;
                    }
                    revision += 1;
                    let (cols, rows) = edit.size;
                    view.size = edit.size;
                    request.clear();
                    writeln!(
                        request,
                        "size\t{cols}\t{rows}\nresize\t{revision}\t{}",
                        edit.snapshot
                    )?;
                    send.write_all(&request)?;
                }
                continue;
            }
            revision += 1;
            view.first = FirstFrame::Idle;
            match action {
                "env" | "shell" if !data.chars().any(|c| c.is_control() && c != '\t') => {
                    writeln!(send, "{line}")?
                }
                "auto" | "fish" => {
                    let Some(Edit {
                        owner,
                        size,
                        snapshot,
                    }) = parse_edit(data, action == "fish", &mut normalized)
                    else {
                        view.draw(&mut tty, "")?;
                        continue;
                    };
                    // Skip the coalescing delay once Fish has drained the tty.
                    // A pending shortcut may not supply a replacement edit.
                    // Buffered packets may include another edit.
                    let buffered = !self.reader.buffer().is_empty();
                    let drained = action == "fish" && !buffered && !more_input(&tty);
                    view.owner = owner;
                    if view.rows > 0 && view.snapshot == snapshot && view.size == size {
                        // A repaint after the navigation key
                        // itself must not rerank or reset this selection.
                        continue;
                    }
                    view.size = size;
                    if view.rows > 0 && view.snapshot != snapshot {
                        view.draw(&mut tty, "")?;
                    }
                    snapshot.clone_into(&mut view.snapshot);
                    view.first = FirstFrame::Queued;
                    if buffered {
                        continue;
                    }
                    if !drained {
                        if action == "fish" {
                            // Fish is still reading the tty. Give it a chance
                            // to queue several prefixes before waking on the
                            // first one. Never read the tty or delay a lone key.
                            std::thread::sleep(Duration::from_micros(350));
                        }
                        // A shortcut may leave the edit unchanged. Keep the
                        // current snapshot unless another packet arrives.
                        if edit_pending(self.reader.get_ref(), Duration::from_millis(1))? {
                            continue;
                        }
                    }
                    view.request_first(&mut send, &mut request, revision)?;
                }
                "clear" => view.draw(&mut tty, "")?,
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
    use super::{Edit, FirstFrame, Overlay, PACKET_LIMIT, parse_edit, read_packet};
    use std::io::BufReader;

    #[test]
    fn resizing_needs_the_same_pending_or_visible_edit_and_a_new_geometry() {
        let mut view = Overlay {
            owner: 7,
            rows: 6,
            size: (110, 26),
            snapshot: "6\t/tmp\tgit sw".to_owned(),
            ..Default::default()
        };
        let mut scratch = String::new();
        for (packet, expected) in [
            ("7\t55\t16\t6\t/tmp\tgit sw", true),
            ("7\t110\t16\t6\t/tmp\tgit sw", true),
            ("7\t110\t26\t6\t/tmp\tgit sw", false),
            ("8\t55\t16\t6\t/tmp\tgit sw", false),
            ("7\t55\t16\t5\t/tmp\tgit sw", false),
            ("7\t55\t16\t6\t/var\tgit sw", false),
            ("7\t55\t16\t6\t/tmp\tgit sh", false),
        ] {
            let edit = parse_edit(packet, false, &mut scratch).unwrap();
            assert_eq!(view.needs_reflow(&edit), expected, "{packet}");
        }
        view.rows = 0;
        let edit = parse_edit("7\t55\t16\t6\t/tmp\tgit sw", false, &mut scratch).unwrap();
        assert!(!view.needs_reflow(&edit));
        for first in [FirstFrame::Queued, FirstFrame::Requested] {
            view.first = first;
            assert!(view.needs_reflow(&edit));
            assert!(!view.needs_reflow(&Edit { owner: 8, ..edit }));
            assert!(!view.needs_reflow(&Edit {
                size: view.size,
                ..edit
            }));
        }
    }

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
        let trailer = "fish\t123\t80\t23\t/项目 one";
        let mut scratch = String::new();
        assert_eq!(
            parse_edit(&format!("2\n中🫐tail\n{trailer}"), true, &mut scratch),
            Some(Edit {
                owner: 123,
                size: (80, 23),
                snapshot: "2\t/项目 one\t中🫐tail"
            })
        );
        for data in [
            "2\ncut",
            "2\nfirst\nsecond\n",
            "1\nx\ty\n",
            "bad\nx\n",
            "2\n🫐\n",
        ] {
            assert!(parse_edit(&format!("{data}{trailer}"), true, &mut scratch).is_none());
        }
        for packet in [
            "0\nx\nfish\t1\t2\t3\t/tmp\tbad",
            "0\nx\nfish\t1\t2\t3\trelative",
            "1\nx\nfish\t1\t0a\t3\t/tmp",
            "1\nx\nfish\t1\t2\t3\t/tmp\n",
            "1\nx\n1\t2\t3\t/tmp",
            "1\nx\nfish\t1\t2\t3\t",
            "1\nx\nfish",
        ] {
            assert!(parse_edit(packet, true, &mut scratch).is_none());
        }
        assert_eq!(
            parse_edit("1\nx\nfish\t1\t80\t20\t/tmp", true, &mut scratch)
                .unwrap()
                .snapshot,
            "1\t/tmp\tx"
        );
    }

    #[test]
    fn direct_snapshots_are_bounded_and_use_character_offsets() {
        let valid =
            |s: &str| parse_edit(&format!("1\t80\t20\t{s}"), false, &mut String::new()).is_some();
        assert!(valid("2\t/项目\t中🫐"));
        assert!(valid("0\t/tmp\ta"));
        for line in [
            "3\t/tmp\t中🫐",
            "0\t/tmp\t",
            "1\trel\tx",
            "1\t/tmp\tx\ty",
            "0\t/\tx\ry",
        ] {
            assert!(!valid(line));
        }
        assert!(!valid(&format!("0\t/tmp\t{}", "x".repeat(32769))));
    }
}
