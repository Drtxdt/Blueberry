use super::*;
use crossterm::{
    event::{self, Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind},
    terminal,
};
use std::{fs::File, io::Read};

struct Display {
    tty: File,
    raw: bool,
}
impl Display {
    fn enter() -> Result<Self> {
        let file = File::options().write(true).open("/dev/tty")?;
        terminal::enable_raw_mode()?;
        let mut guard = Self {
            tty: file,
            raw: true,
        };
        guard
            .tty
            .write_all(b"\x1b[?1049h\x1b[?25l\x1b[?2004h\x1b[?1000h\x1b[?1006h")?;
        Ok(guard)
    }

    // On error or outside a Linux Fish binding, Drop restores the tty
    // after leaving the alternate screen as usual.
    #[cfg(target_os = "linux")]
    fn finish(mut self, fish_owner: Option<i32>) {
        use nix::unistd::{getpgrp, getppid, tcgetpgrp};
        let Some(owner) = fish_owner else { return };
        let parent = getppid();
        if owner > 1
            && parent.as_raw() == owner
            && getpgrp() == parent
            && tcgetpgrp(&self.tty).ok() == Some(parent)
            && terminal::disable_raw_mode().is_ok()
        {
            self.raw = false;
            queue_fish_interrupt(&self.tty);
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn finish(self, _fish_owner: Option<i32>) {}
}

// Fish invokes the foreground client in a command substitution. A SIGINT
// between restoring the main screen and the end of that binding can abort
// the substitution instead of cancelling the edit. Keep Ctrl+C as a queued
// key during this interval. Fish reinstalls its own termios with TCSANOW
// when returning from a binding, without discarding pending input.
#[cfg(target_os = "linux")]
fn queue_fish_interrupt(tty: &File) {
    use nix::sys::termios::{LocalFlags, SetArg, SpecialCharacterIndices, tcgetattr, tcsetattr};
    let Ok(mut mode) = tcgetattr(tty) else {
        return;
    };
    let intr = SpecialCharacterIndices::VINTR as usize;
    let flags = mode.local_flags;
    if flags.contains(LocalFlags::ISIG)
        && !flags.intersects(LocalFlags::ICANON | LocalFlags::ECHO)
        && mode.control_chars[intr] == 3
    {
        mode.control_chars[intr] = nix::libc::_POSIX_VDISABLE;
        let _ = tcsetattr(tty, SetArg::TCSANOW, &mode);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn fish_handoff_only_changes_the_default_interrupt_in_reader_mode() {
    use nix::sys::termios::{
        LocalFlags as F, SetArg, SpecialCharacterIndices, tcgetattr, tcsetattr,
    };
    let pair = nix::pty::openpty(None, None).unwrap();
    let tty = File::from(pair.slave);
    let intr = SpecialCharacterIndices::VINTR as usize;
    for (flags, key, expected) in [
        (F::ISIG | F::ICANON, 3, 3),
        (F::ISIG | F::ECHO, 3, 3),
        (F::empty(), 3, 3),
        (F::ISIG, 7, 7),
        (F::ISIG, 3, nix::libc::_POSIX_VDISABLE),
    ] {
        let mut mode = tcgetattr(&tty).unwrap();
        mode.local_flags = flags;
        mode.control_chars[intr] = key;
        tcsetattr(&tty, SetArg::TCSANOW, &mode).unwrap();
        let mut wanted = tcgetattr(&tty).unwrap();
        wanted.control_chars[intr] = expected;
        queue_fish_interrupt(&tty);
        let actual = tcgetattr(&tty).unwrap();
        assert_eq!(actual.control_chars, wanted.control_chars);
        assert_eq!(actual.local_flags, wanted.local_flags);
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self
            .tty
            .write_all(b"\x1b[0m\x1b[?1006l\x1b[?1000l\x1b[?2004l\x1b[?25h\x1b[?1049l");
        if self.raw {
            let _ = terminal::disable_raw_mode();
        }
    }
}

fn next_event() -> Result<Option<String>> {
    loop {
        let name = match event::read()? {
            Event::Resize(_, _) => "redraw",
            Event::Paste(s) if !s.chars().any(char::is_control) && s.len() <= 8192 => {
                return Ok(Some(format!("type:{s}")));
            }
            Event::Key(k) if !k.is_release() => match k.code {
                KeyCode::Char(c) if k.modifiers.contains(KeyModifiers::CONTROL) => match c {
                    'c' | 'g' | 'd' => return Ok(None),
                    'n' => "next",
                    'p' => "prev",
                    'f' => "filter",
                    't' => "mark",
                    'u' => "clear",
                    _ => continue,
                },
                KeyCode::Char(c) if !c.is_control() => return Ok(Some(format!("type:{c}"))),
                KeyCode::Up => "prev",
                KeyCode::Down => "next",
                KeyCode::Tab => "tab",
                KeyCode::BackTab => "back",
                KeyCode::Enter => "enter",
                KeyCode::Esc => return Ok(None),
                KeyCode::Backspace => "delete",
                KeyCode::Delete => "delete_right",
                KeyCode::Left => "left",
                KeyCode::Right => "right",
                KeyCode::Home => "home",
                KeyCode::End => "end",
                KeyCode::PageUp => "page_up",
                KeyCode::PageDown => "page_down",
                KeyCode::F(1) => "details",
                _ => continue,
            },
            Event::Mouse(m) => {
                let action = match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => "click",
                    MouseEventKind::ScrollUp => "wheel_up",
                    MouseEventKind::ScrollDown => "wheel_down",
                    _ => continue,
                };
                return Ok(Some(format!("{action}:{}:{}", m.column, m.row)));
            }
            _ => continue,
        };
        return Ok(Some(name.into()));
    }
}

// Forking a large pwsh process for every F6/F7 can pause the editor for
// tens of milliseconds. The relay sleeps on a private pipe between requests.
// Keep a fresh foreground client for each menu so crossterm cannot deliver
// type-ahead (or a pending Escape) from a previous invocation.
#[cfg(blueberry_linux_editor)]
fn relay() -> Result<u32> {
    use std::{io::IsTerminal, process::Stdio};
    let mut input = std::io::stdin().lock();
    ensure!(!input.is_terminal(), "Expected a private editor pipe");
    let program = env::current_exe()?;
    loop {
        let mut request = String::new();
        if !read_line(&mut input, &mut request)? {
            return Ok(0);
        }
        let (kind, point, cwd, line) = relay_request(&request).context("Invalid editor request")?;
        let mut client = Command::new(&program)
            .current_dir(cwd)
            .args(["__editor", kind, &point.to_string(), "live"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let sent = client.stdin.take().unwrap().write_all(line.as_bytes());
        let reply = client.wait_with_output()?;
        let mut output = std::io::stdout().lock();
        if sent.is_ok() && reply.status.success() && !reply.stdout.is_empty() {
            output.write_all(&reply.stdout)?;
        } else {
            output.write_all(b"\n")?;
        }
        output.flush()?;
    }
}

#[cfg(any(blueberry_linux_editor, test))]
fn relay_request(input: &str) -> Option<(&str, usize, &Path, &str)> {
    let mut fields = input.splitn(4, '\t');
    let kind = fields.next()?;
    let point = fields.next()?.parse::<usize>().ok()?;
    let cwd = fields.next()?;
    let line = fields.next()?;
    (matches!(kind, "menu" | "hub")
        && cwd.starts_with('/')
        && line.len() <= 32768
        && point <= line.chars().count()
        && !cwd.chars().chain(line.chars()).any(char::is_control))
    .then_some((kind, point, Path::new(cwd), line))
}

#[test]
fn foreground_relay_limits_each_request_to_a_complete_line() {
    assert_eq!(
        relay_request("menu\t2\t/tmp/中文\t🍇中 x"),
        Some(("menu", 2, Path::new("/tmp/中文"), "🍇中 x"))
    );
    assert!(relay_request("hub\t0\t/\t").is_some());
    for bad in [
        "exit\t0\t/\t",
        "menu\t1\t/\t",
        "menu\t0\t.\t",
        "menu\t0\t/\tcmd\tline",
        "menu\t1\t/\t🍇\r",
        "menu\t0\t/\0\t",
    ] {
        assert!(relay_request(bad).is_none());
    }
}

// The command is followed by NUL-separated lists of newline-delimited
// names. A byte limit can land inside a name, even inside one scalar.
// One byte of lookahead distinguishes an exact fit from a cut record.
fn editor_input(reader: impl Read, live: bool) -> Result<Option<String>> {
    let mut data = Vec::new();
    reader
        .take(EDITOR_PACKET_LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() > EDITOR_PACKET_LIMIT {
        data.truncate(EDITOR_PACKET_LIMIT);
        // A live snapshot is a single record. Never shorten that record
        // or the original command line to make it fit.
        if live || !data.contains(&0) {
            return Ok(None);
        }
        if let Some(end) = data.iter().rposition(|&b| matches!(b, 0 | b'\n')) {
            data.truncate(end + 1);
        }
    }
    Ok(Some(String::from_utf8(data)?))
}

#[test]
fn manual_input_keeps_only_complete_names_at_the_byte_limit() {
    for header in ["3\nsyn\n\0\0source_valid\n", "syn\0\0source_valid\n"] {
        for (suffix, room) in [
            ("synthetic_actual\n", "synthetic".len()),
            ("synthetic中\n", "synthetic".len() + 1),
        ] {
            let padding = "x".repeat(EDITOR_PACKET_LIMIT - header.len() - room - 1);
            let raw = format!("{header}{padding}\n{suffix}");
            let mut bytes = raw.as_bytes();
            let text = editor_input(&mut bytes, false).unwrap().unwrap();
            assert_eq!(raw.len() - bytes.len(), EDITOR_PACKET_LIMIT + 1);
            let (body, names) = text.split_once('\0').unwrap();
            assert_eq!(body, header.split_once('\0').unwrap().0);
            assert_eq!(
                context::session_names(names, std::iter::empty()),
                "\tsource_valid \t\t"
            );
        }
    }
}

#[test]
fn editor_input_preserves_exact_fits_and_never_shortens_edits_or_live_data() {
    let header = "1\nx\n\0\0";
    let fits = format!("{header}{}", "a".repeat(EDITOR_PACKET_LIMIT - header.len()));
    for live in [false, true] {
        assert_eq!(
            editor_input(fits.as_bytes(), live).unwrap().as_deref(),
            Some(fits.as_str())
        );
    }
    let over = format!("{fits}z");
    assert!(editor_input(over.as_bytes(), true).unwrap().is_none());
    let line = vec![b'x'; EDITOR_PACKET_LIMIT + 1];
    assert!(editor_input(&line[..], false).unwrap().is_none());
    assert!(editor_input(b"x\0\xff\n".as_slice(), false).is_err());
}

// Both commandline builtins append one newline. Remove exactly the
// framing bytes. A second line (even an empty one) is never an edit.
fn fish_snapshot(input: &str) -> Option<(usize, &str)> {
    let (cursor, line) = input.strip_suffix('\n')?.split_once('\n')?;
    let point = cursor.parse().ok()?;
    (line.len() <= 32768 && !line.chars().any(char::is_control) && point <= line.chars().count())
        .then_some((point, line))
}

#[test]
fn fish_snapshot_preserves_whitespace_and_checks_scalar_offsets() {
    assert_eq!(fish_snapshot("0\n\n"), Some((0, "")));
    assert_eq!(fish_snapshot("3\n 中🍇  \n"), Some((3, " 中🍇  ")));
    for bad in [
        "1\n",
        "0\nabc",
        "\n\n",
        "1\n\n",
        "2\n🍇\n",
        "1\ngit\n\n",
        "2\nab\ncd\n",
        "1\nx\tbad\n",
        "0\nx\r\n",
        "0\n\0\n",
    ] {
        assert!(fish_snapshot(bad).is_none());
    }
    assert!(fish_snapshot(&format!("0\n{}\n", "x".repeat(32769))).is_none());
}

// The automatic Fish adapter appends the same four fields it sends at
// the prompt. Reject a partial line or a second record before forwarding.
fn fish_live_names(input: &str) -> Option<&str> {
    let packet = input.strip_suffix('\n')?;
    (input.len() + "panel-shell\t".len() <= EDITOR_PACKET_LIMIT
        && packet.starts_with('\t')
        && packet.split('\t').count() == 4
        && !packet.chars().any(|c| c.is_control() && c != '\t'))
    .then_some(packet)
}

#[test]
fn fish_live_names_require_one_complete_record() {
    let room = EDITOR_PACKET_LIMIT - "panel-shell\t\t\t\t\n".len();
    let fits = format!("\t{}\t\t\n", "x".repeat(room));
    assert!(fish_live_names(&fits).is_some());
    let over = format!("\t{}x\t\t\n", "x".repeat(room));
    assert!(fish_live_names(&over).is_none());
    assert_eq!(fish_live_names("\t\t\t\n"), Some("\t\t\t"));
    assert_eq!(
        fish_live_names("\t新的 函数\tcd\tHOME\n"),
        Some("\t新的 函数\tcd\tHOME")
    );
    for bad in [
        "",
        "\tfoo\tcd\tHOME",
        "foo\tbar\tcd\tHOME\n",
        "\tfoo\tcd\n",
        "\ta\tb\tc\td\n",
        "\tfoo\tcd\tHOME\nshell\n",
        "\tfoo\0bar\tcd\tHOME\n",
        "\tfoo\tcd\tHOME\r\n",
    ] {
        assert!(fish_live_names(bad).is_none());
    }
}

/// Buffer bytes and the Fish cursor stay off the command line. They
/// travel through stdin. Never print executable shell syntax or terminal
/// escapes on the return channel.
pub fn interact() -> Result<u32> {
    let mut args = env::args().skip(2);
    let kind = args.next().context("Missing operation")?;
    #[cfg(blueberry_linux_editor)]
    if kind == "relay" {
        return relay();
    }
    ensure!(kind == "menu" || kind == "hub", "Invalid operation");
    let cursor = args.next().context("Missing cursor")?;
    let fish = cursor == "fish";
    let live = args.next().as_deref() == Some("live");
    let Some(input) = editor_input(std::io::stdin(), live)? else {
        return Ok(0);
    };
    let (body, names) = input.split_once('\0').unwrap_or((&input, ""));
    let (point, line) = if fish {
        let Some(snapshot) = fish_snapshot(body) else {
            return Ok(0);
        };
        snapshot
    } else {
        (cursor.parse::<usize>()?, body)
    };
    let cwd = env::current_dir()?;
    let cwd = cwd.to_str().context("Non UTF-8 cwd")?;
    if line.len() > 32768 || cwd.chars().chain(line.chars()).any(char::is_control) {
        return Ok(0);
    }
    let socket =
        UnixStream::connect(env::var_os("BLUEBERRY_EDITOR_SOCKET").context("No active session")?)?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut input = BufReader::new(&socket);
    let mut output = &socket;
    // Format each operation in memory before waking the session worker.
    // Keep independent line limits for env, names and the initial edit.
    let mut request = Vec::new();
    // An automatic editor has already supplied its state on a persistent
    // connection. Do not overwrite it with a subshell's incomplete view.
    if !live {
        let exported = env::vars_os().filter_map(|(key, _)| key.into_string().ok());
        let packet = context::session_names(names, exported);
        writeln!(request, "env\t{}\nshell\t{packet}", session::packet())?;
    } else if fish {
        // Fish itself enumerated these names in the active reader.
        // Keep its live environment and order this update before the menu
        // on the same stream, independently of automatic FIFO traffic.
        let Some(packet) = fish_live_names(names) else {
            return Ok(0);
        };
        writeln!(request, "panel-shell\t{packet}")?;
    }
    let fish_owner = if fish {
        args.next().and_then(|owner| owner.parse().ok())
    } else {
        None
    };
    writeln!(request, "{kind}\t0\t{point}\t{cwd}\t{line}")?;
    output.write_all(&request)?;
    let mut display = Display::enter()?;
    let mut action = String::from("redraw");
    let mut buffer = String::new();
    loop {
        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        request.clear();
        writeln!(request, "{cols}\t{rows}\t{action}")?;
        output.write_all(&request)?;
        ensure!(read_line(&mut input, &mut buffer)?, "Session ended");
        let (mode, payload) = buffer.split_once('\t').context("Invalid reply")?;
        match mode {
            "close" => break,
            "edit" => {
                let (offset, text) = payload.split_once('\t').context("Invalid edit")?;
                let offset = offset.parse::<usize>()?;
                ensure!(
                    offset <= text.chars().count() && !text.chars().any(char::is_control),
                    "Unsafe edit"
                );
                display.finish(fish_owner);
                if fish {
                    // The originating editor verifies both fields again before applying.
                    println!("{point}\t{line}\t{offset}\t{text}");
                } else {
                    println!("{offset}\t{text}");
                }
                return Ok(0);
            }
            "watch" if payload.is_empty() => {}
            "paint" | "loading" | "watch" => {
                let frame = serde_json::from_str::<String>(payload)?;
                display.tty.write_all(frame.as_bytes())?;
                display.tty.flush()?;
            }
            _ => anyhow::bail!("Unknown reply"),
        }
        if mode == "loading" && !event::poll(Duration::from_millis(80))? {
            action = "refresh".into();
            continue;
        }
        if mode == "watch" && !event::poll(Duration::from_millis(250))? {
            action = "watch".into();
            continue;
        }
        let Some(next) = next_event()? else { break };
        action = next;
    }
    display.finish(fish_owner);
    Ok(0)
}
