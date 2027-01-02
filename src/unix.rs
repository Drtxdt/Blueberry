//! One completion worker per interactive Unix shell. The original shell owns
//! the editable line. A foreground client owns /dev/tty only while a manual
//! menu is visible. The service never reads from stdin or the terminal.
use crate::{
    command::TextEdit,
    completion,
    config::{self, Config},
    engine::CommandIndex,
    model::{Candidate, Completion, Replacement},
    ranking::Learning,
    session_edit::{CursorUnit, Snapshot},
    sources,
    spec_catalog::Catalog,
    workbench::Workbench,
};
use anyhow::{Context, Result, ensure};
use blueberry_cli::Shell;
use std::{
    collections::BTreeMap,
    env,
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

mod client;
mod context;
mod inline;
mod overlay;
mod panel;
#[cfg(blueberry_linux_editor)]
pub(crate) mod pwsh;
mod ros_graph;
mod session;
pub use client::interact;

struct Engine {
    shell: Shell,
    settings: Config,
    catalog: Arc<Catalog>,
    session: session::Session,
    local: context::Local,
    graph: ros_graph::Graph,
    learning: Option<Learning>,
    revisions: AtomicU64,
}
impl Engine {
    fn new(
        shell: Shell,
        settings: Config,
        path: &Path,
        report: PathBuf,
        config_file: PathBuf,
    ) -> Result<Self> {
        let catalog = if path.try_exists()? {
            Catalog::load_user_dir(path)?
        } else {
            Catalog::builtin().clone()
        };
        let learning = (settings.learning.enabled && !settings.history.is_private())
            .then(|| Learning::new(config::statistics_path()));
        Ok(Self {
            shell,
            settings,
            catalog: Arc::new(catalog),
            graph: ros_graph::Graph::new(config_file, report.with_file_name("ros2.json")),
            session: session::Session::new(report, shell == Shell::Pwsh)?,
            local: Default::default(),
            learning,
            revisions: AtomicU64::new(1),
        })
    }
    fn query_for(
        &self,
        s: &Snapshot,
        cwd: &Path,
        local: &context::Local,
        client: Option<(u64, &session::Writer)>,
    ) -> (Completion, Option<session::PendingIndex>) {
        let (runtime, index, pending) = self.session.snapshot();
        let posix = !s.shell.powershell();
        let context = if posix {
            blueberry_parser::posix::context(&s.line, s.cursor)
        } else {
            index.input_context(&s.line, s.cursor)
        };
        let usage = self.learning.as_ref().map(Learning::snapshot);
        let (mut base, mut request) = completion::plan_window(
            &index,
            &self.catalog,
            &s.line,
            s.cursor,
            cwd,
            Some(&context),
            s.revision,
            local.environment(&runtime.vars, &context),
            self.settings.completion.fuzzy,
            self.settings.dynamic_for(&context.command),
            &self.settings.descriptions,
            s.shell,
            completion::MenuWindow {
                usage: usage.as_deref(),
                limit: Some(self.settings.completion.max_results),
                ..Default::default()
            },
        );
        completion::apply_dialect(s.shell, &mut base, &mut request);
        if request.context.command == "ros2"
            && !request.context.suppressed
            && !request.context.prefix.starts_with(['-', '$'])
            && let Some(resource) = ros_graph::Resource::for_arguments(&request.context.arguments)
        {
            request.paths = false;
            request.project = false;
            self.graph.project(
                resource,
                &runtime.vars,
                client,
                &mut base,
                self.settings.english(&s.line),
                &request.context.prefix,
            );
        }
        if self.settings.dynamic_for(&context.command) {
            local.extend(s, &context, cwd, &mut base);
        }
        // Never queue a foreground menu behind an unrelated slow auto-query.
        let parts = match runtime.sources.try_lock() {
            Ok(mut sources) => sources.collect(&request),
            Err(_) => sources::collect_once(&request),
        };
        if request.project && request.provider.as_deref() == Some("python.modules") {
            // Builtin hints for third-party packages are not proof that the
            // active interpreter can run them. Keep their richer descriptions
            // only when the matching module is present.
            base.candidates.retain(|row| {
                !matches!(row.label.as_str(), "pip" | "pytest")
                    || parts[0]
                        .candidates
                        .iter()
                        .any(|found| found.label == row.label)
            });
        }
        let mut result = completion::merge(
            base,
            &request,
            [Some(&parts[0]), Some(&parts[1])],
            usage.as_deref(),
            self.settings.completion.max_results,
            &self.settings.descriptions,
        );
        if context.command_position {
            let prefix = &context.prefix;
            // Keep exact and learned picks ahead of documented tools, then
            // preserve the existing order among equally strong matches.
            result.candidates.sort_by_cached_key(|c| {
                let known = self.catalog.describe_command(&c.label).is_some();
                let learned = usage
                    .as_ref()
                    .is_some_and(|u| u.score_id(c.identity(), cwd).0 > 0);
                (
                    crate::ranking::match_class(&c.label, prefix, request.fuzzy),
                    !learned,
                    !known,
                )
            });
            for row in &mut result.candidates {
                if row.source.starts_with("shell.")
                    && row.description_source != "user"
                    && let Some(desc) = self.catalog.describe_command(&row.label)
                {
                    row.detail = std::mem::replace(&mut row.description, desc.to_owned());
                    if self.settings.english(&s.line) {
                        row.detail = crate::locale::term(&row.detail).to_owned();
                        if let Some(summary) = crate::locale::description(&row.label) {
                            row.description = summary.to_owned();
                        }
                    }
                }
            }
        }
        result
            .candidates
            .retain(|row| !row.insert_text.chars().any(char::is_control));
        (result, pending.filter(|_| context.command_position))
    }
    fn accept(
        &self,
        s: &Snapshot,
        c: &Completion,
        row: &Candidate,
        cwd: &Path,
    ) -> Result<Snapshot> {
        let edit = self.preview(s, c, row)?;
        if let Some(learning) = &self.learning {
            learning.accepted(row.identity(), cwd);
        }
        Ok(edit)
    }
    fn preview(&self, s: &Snapshot, c: &Completion, row: &Candidate) -> Result<Snapshot> {
        let range = row.replacement.unwrap_or(Replacement {
            start: c.replace_start,
            end: c.replace_end,
        });
        let mut insert = row.insert_text.clone();
        if s.shell.powershell()
            && crate::paths::close_directory_quote(
                row.kind,
                &mut insert,
                s.line.get(range.end..).context("invalid directory edit")?,
            )
        {
            let mut edit = s.accept(s, range, &insert)?;
            edit.cursor -= 1;
            return Ok(edit);
        }
        if self.settings.completion.append_space
            && row.append_space
            && range.end == s.line.len()
            && !insert.ends_with(' ')
        {
            insert.push(' ');
        }
        s.accept(s, range, &insert)
    }
    fn snapshot(&self, line: &str, cursor: usize) -> Result<Snapshot> {
        ensure!(
            !line.chars().any(char::is_control),
            "Unsupported multiline or control input"
        );
        Snapshot::new(
            self.shell,
            self.revisions.fetch_add(1, Ordering::Relaxed),
            line.into(),
            cursor,
            CursorUnit::Character,
        )
    }
    fn serve(&self, stream: UnixStream) -> Result<()> {
        let mut input = BufReader::new(&stream);
        let mut out = &stream;
        let mut automatic = None;
        let mut panel_local = None;
        let writer = Arc::new(std::sync::Mutex::new(stream.try_clone()?));
        let mut screen = (80, 24);
        let mut buffer = String::new();
        while read_line(&mut input, &mut buffer)? {
            if let Some(data) = buffer.strip_prefix("env\t") {
                let previous = self.session.runtime();
                self.session.update(data)?;
                if !Arc::ptr_eq(&previous, &self.session.runtime()) {
                    self.graph.invalidate();
                }
                automatic = None;
                continue;
            }
            if let Some(data) = buffer.strip_prefix("shell\t") {
                self.local.shell(data)?;
                automatic = None;
                continue;
            }
            if let Some(data) = buffer.strip_prefix("panel-shell\t") {
                panel_local = Some(self.local.for_panel(data)?);
                continue;
            }
            if let Some(data) = buffer.strip_prefix("size\t") {
                if let Some((w, h)) = data.split_once('\t') {
                    screen = (w.parse()?, h.parse()?);
                }
                continue;
            }
            let mut parts = buffer.splitn(5, '\t');
            let kind = parts.next().unwrap_or("");
            let id = parts.next().context("Missing request id")?.parse::<u64>()?;
            let point = parts.next().context("Missing cursor")?.parse::<usize>()?;
            let cwd = PathBuf::from(parts.next().context("Missing cwd")?);
            ensure!(cwd.is_absolute(), "Relative cwd");
            let line = parts.next().context("Missing buffer")?;
            let snapshot = self.snapshot(line, point)?;
            match kind {
                "menu" | "hub" => {
                    let local = panel_local.as_ref().unwrap_or(&self.local);
                    panel::Panel::new(self, local, snapshot, &cwd, kind == "hub")
                        .drive(&mut input, &mut out)?;
                    return Ok(());
                }
                "auto" | "next" | "prev" | "take" | "accepted" | "resize" => {
                    let mut response = String::new();
                    let mut watch = None;
                    if kind == "auto" {
                        automatic = None;
                        let policy =
                            crate::trigger::policy(&self.settings, line, snapshot.cursor, false);
                        if policy.show && !line.trim().is_empty() {
                            if !input.buffer().is_empty() || edit_pending(&stream, policy.delay)? {
                                continue;
                            }
                            let (rows, pending) =
                                self.query_for(&snapshot, &cwd, &self.local, Some((id, &writer)));
                            watch = pending;
                            if !rows.candidates.is_empty() {
                                automatic = Some((snapshot, cwd.clone(), rows, 0usize));
                            }
                        }
                    }
                    if let Some((s, root, rows, selected)) = &mut automatic
                        && line == s.line
                        && point == s.point(CursorUnit::Character)
                        && root == &cwd
                        && (kind == "auto"
                            || !ros_graph::Graph::has_live(rows)
                            || self.graph.current(Some((id, &writer))))
                    {
                        let n = rows.candidates.len();
                        match kind {
                            "prev" => *selected = (*selected + n - 1) % n,
                            "next" => *selected = (*selected + 1) % n,
                            _ => {}
                        }
                        if kind == "accepted" {
                            if let Some(learning) = &self.learning {
                                learning.accepted(rows.candidates[*selected].identity(), &cwd);
                            }
                            continue;
                        } else if kind == "take" {
                            let patch = self.accept(s, rows, &rows.candidates[*selected], &cwd)?;
                            response = format!(
                                "edit\t{}\t{}",
                                patch.point(CursorUnit::Character),
                                patch.line
                            );
                        } else {
                            let preview = self.preview(s, rows, &rows.candidates[*selected])?;
                            response =
                                inline::frame(&self.settings, rows, *selected, s, screen, &preview);
                        }
                    }
                    let mut out = writer.lock().unwrap();
                    writeln!(out, "{id}\t{response}")?;
                    if let Some(seen) = watch
                        && self.session.changed_or_watch(seen, id, &writer)
                    {
                        writeln!(out, "{id}\trefresh")?;
                    }
                }
                _ => anyhow::bail!("Unsupported editor request"),
            }
        }
        Ok(())
    }
}

// Prefer a newer packet without consuming it. SO_RCVTIMEO and O_NONBLOCK
// also affect other handles, including the asynchronous refresh writer.
fn edit_pending(fd: impl std::os::fd::AsFd, delay: Duration) -> Result<bool> {
    use nix::poll::{PollFd, PollFlags, poll};
    let mut fds = [PollFd::new(fd.as_fd(), PollFlags::POLLIN)];
    wait_for_edit(delay, |timeout| poll(&mut fds, timeout))
}

// poll(2) can return EINTR even with SA_RESTART. Never tear down a live
// menu on a signal or start the whole debounce interval over again.
fn wait_for_edit(
    delay: Duration,
    mut wait: impl FnMut(nix::poll::PollTimeout) -> nix::Result<i32>,
) -> Result<bool> {
    let start = (!delay.is_zero()).then(std::time::Instant::now);
    let mut remaining = delay;
    loop {
        let millis = remaining.as_nanos().div_ceil(1_000_000);
        match wait(nix::poll::PollTimeout::try_from(millis)?) {
            Err(nix::errno::Errno::EINTR) if remaining.is_zero() => return Ok(false),
            Err(nix::errno::Errno::EINTR) => {
                remaining = delay.saturating_sub(start.unwrap().elapsed());
            }
            result => return Ok(result? != 0),
        }
    }
}

const EDITOR_PACKET_LIMIT: usize = 131_072;

fn read_line(reader: &mut impl BufRead, line: &mut String) -> Result<bool> {
    use std::io::Read;
    line.clear();
    let n = reader.take(EDITOR_PACKET_LIMIT as u64).read_line(line)?;
    if n == 0 {
        return Ok(false);
    }
    ensure!(line.ends_with('\n'), "Too long or incomplete editor packet");
    line.pop();
    Ok(true)
}

// Each manual menu opens a short-lived connection. Keep at most one idle
// thread. A zero-capacity handoff never queues a menu behind a long-lived
// editor or a slow peer.
fn editor_dispatch<T: Send + 'static>(serve: fn(T)) -> impl FnMut(T) {
    use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
    let mut idle: Option<SyncSender<T>> = None;
    move |request| {
        let first = match &idle {
            None => request,
            Some(sender) => match sender.try_send(request) {
                Ok(()) => return,
                Err(TrySendError::Full(job) | TrySendError::Disconnected(job)) => job,
            },
        };
        let (sender, inbox) = sync_channel(0);
        idle = Some(sender);
        std::thread::spawn(move || {
            serve(first);
            for next in inbox {
                serve(next);
            }
        });
    }
}

const EDITOR_SOCKET: &str = "editor.sock";

/// Keep the caller's temp root and the random suffix. Only shorten the
/// session name when this platform cannot address the normal socket path.
pub(crate) fn fit_editor_socket(dir: tempfile::TempDir) -> Result<tempfile::TempDir> {
    use std::os::unix::net::SocketAddr;

    if SocketAddr::from_pathname(dir.path().join(EDITOR_SOCKET)).is_ok() {
        return Ok(dir);
    }
    let root = dir
        .path()
        .parent()
        .context("Missing session directory parent")?;
    let short = tempfile::Builder::new().prefix("bb-sh-").tempdir_in(root)?;
    SocketAddr::from_pathname(short.path().join(EDITOR_SOCKET))
        .context("Editor socket path is too long. Choose a shorter TMPDIR.")?;
    Ok(short)
}

pub fn start(
    command: &mut Command,
    dir: &Path,
    shell: Shell,
    path: Option<&Path>,
) -> Result<String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let socket = dir.join(EDITOR_SOCKET);
    let index_report = dir.join("index.json");
    let server = UnixListener::bind(&socket)?;
    let settings = config::load(path)?;
    let config_file = std::path::absolute(
        path.map(Path::to_owned)
            .unwrap_or_else(config::default_path),
    )?;
    let catalog = completion::catalog_path(&settings, path);
    let unix = &settings.unix;
    let key = |s: &str| -> Result<u8> {
        let n = s
            .strip_prefix('F')
            .context("Expected F5–F12")?
            .parse::<usize>()?;
        [15, 17, 18, 19, 20, 21, 23, 24]
            .get(n.wrapping_sub(5))
            .copied()
            .context("Expected F5–F12")
    };
    let (trigger, hub) = (key(&unix.trigger)?, key(&unix.hub)?);
    ensure!(trigger != hub, "Duplicate menu keys");
    let shortcuts = (unix.trigger.clone(), unix.hub.clone());
    command.env("BLUEBERRY_EDITOR_SOCKET", &socket);
    let auto = unix.automatic
        && settings.completion.auto_trigger
        && !(settings.trigger.vscode_light
            && env::var("TERM_PROGRAM").is_ok_and(|v| v.eq_ignore_ascii_case("vscode")));
    let overlay = (auto
        && (shell == Shell::Fish || (shell == Shell::Bash && cfg!(blueberry_readline))))
    .then(|| overlay::Link::new(dir))
    .transpose()?;
    #[cfg(blueberry_readline)]
    if auto && shell == Shell::Bash {
        std::fs::write(
            dir.join("readline.so"),
            include_bytes!(concat!(env!("OUT_DIR"), "/readline.so")),
        )?;
    }
    std::thread::Builder::new()
        .name("blueberry-session".into())
        .spawn(move || {
            let Ok(engine) = Engine::new(shell, settings, &catalog, index_report, config_file)
            else {
                eprintln!("Blueberry: cannot load completion catalog");
                return;
            };
            let engine = Arc::new(engine);
            if let Some(link) = overlay {
                let work = engine.clone();
                std::thread::spawn(move || {
                    if let Err(e) = link.run(work) {
                        eprintln!(
                            "Blueberry: automatic menu unavailable ({e}). Use the manual menu key."
                        );
                    }
                });
            }
            if engine.settings.history.use_native() && engine.learning.is_some() {
                let work = engine.clone();
                std::thread::spawn(move || {
                    if let Some(learning) = &work.learning {
                        learning.set_history(crate::native_history::read(work.shell));
                    }
                });
            }
            let mut dispatch = editor_dispatch(|(worker, stream): (Arc<Engine>, UnixStream)| {
                let _ = worker.serve(stream);
            });
            for stream in server.incoming().flatten() {
                if Arc::strong_count(&engine) > 8 {
                    continue;
                }
                dispatch((engine.clone(), stream));
            }
        })?;
    let source = match shell {
        Shell::Bash => include_str!("../shell/adapters/enhanced.bash"),
        Shell::Zsh => include_str!("../shell/adapters/enhanced.zsh"),
        Shell::Fish => include_str!("../shell/adapters/enhanced.fish"),
        #[cfg(blueberry_linux_editor)]
        Shell::Pwsh => pwsh::ADAPTER,
        _ => anyhow::bail!("No enhanced adapter for this shell"),
    };
    Ok(source
        .replace("@EXPAND@", &shortcuts.0)
        .replace("@WORKBENCH@", &shortcuts.1)
        .replace("@TRIGGER@", &trigger.to_string())
        .replace("@HUB@", &hub.to_string())
        .replace("@SESSION_KEYS@", &session::KEYS.join(" "))
        .replace("@AUTO@", if auto { "1" } else { "0" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_socket_keeps_the_private_temp_root_at_the_path_limit() -> Result<()> {
        use std::os::unix::net::SocketAddr;

        let root = tempfile::tempdir()?;
        let session = |base: &Path| {
            tempfile::Builder::new()
                .prefix("blueberry-shell-")
                .tempdir_in(base)
        };
        let ordinary = session(root.path())?;
        let address = ordinary.path().join(EDITOR_SOCKET);
        let original = ordinary.path().to_owned();
        let ordinary = fit_editor_socket(ordinary)?;
        assert_eq!(ordinary.path(), original);
        // Find the local platform's limit in bytes, including a Unicode
        // component, without relying on Linux's sockaddr_un layout.
        let mut name = String::from("莓");
        while SocketAddr::from_pathname(
            root.path()
                .join(&name)
                .join(original.file_name().unwrap())
                .join(EDITOR_SOCKET),
        )
        .is_ok()
        {
            name.push('x');
        }
        let nested = root.path().join(&name);
        std::fs::create_dir(&nested)?;
        let long = session(&nested)?;
        let unused = long.path().to_owned();
        assert!(SocketAddr::from_pathname(unused.join(EDITOR_SOCKET)).is_err());
        let compact = fit_editor_socket(long)?;
        assert!(!unused.exists());
        assert_eq!(compact.path().parent(), Some(nested.as_path()));
        let _socket = UnixListener::bind(compact.path().join(EDITOR_SOCKET))?;
        let _ordinary = UnixListener::bind(address)?;
        let deeper = nested.join("more-than-the-shorter-name-saves");
        std::fs::create_dir(&deeper)?;
        let failure = fit_editor_socket(session(&deeper)?).unwrap_err();
        assert!(failure.to_string().contains("TMPDIR"));
        assert_eq!(std::fs::read_dir(&deeper)?.count(), 0);
        Ok(())
    }

    #[test]
    fn manual_dispatch_does_not_wait_for_a_persistent_editor() {
        use std::io::Read;
        let mut dispatch = editor_dispatch(|mut socket: UnixStream| {
            let mut byte = [0];
            if socket.read_exact(&mut byte).is_ok() {
                socket.write_all(&byte).unwrap();
            }
        });
        let (mut first, open) = UnixStream::pair().unwrap();
        dispatch(open);
        for key in [1, 2, 3] {
            let (mut peer, menu) = UnixStream::pair().unwrap();
            dispatch(menu);
            peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            peer.write_all(&[key]).unwrap();
            let mut response = [0];
            peer.read_exact(&mut response).unwrap();
            assert_eq!(response, [key]);
        }
        drop(dispatch);
        first
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        first.write_all(b"x").unwrap();
        let mut response = [0];
        first.read_exact(&mut response).unwrap();
        assert_eq!(response, *b"x");
    }

    #[test]
    fn cache_seeds_names_only_and_does_not_skip_chmod() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let tool = bin.join("two-words");
        std::fs::write(&tool, "").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
        let cache = dir.path().join("cache.json");
        let scan = || crate::engine::Discovery::new(bin.as_os_str(), std::ffi::OsStr::new(""));
        let mut first = scan();
        while !first.step() {}
        let index = first.snapshot();
        index.save(&cache).unwrap();
        let mut next = scan();
        let seed = next.unix_seed(&cache).unwrap();
        assert_eq!(seed.len(), 1);
        assert!(index.same_executables(&seed));
        assert!(!seed.is_complete());
        assert_eq!(
            std::fs::metadata(&cache).unwrap().permissions().mode() & 0o077,
            0
        );
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o600)).unwrap();
        while !next.step() {}
        assert!(!next.snapshot().same_executables(&seed));
        std::fs::write(&cache, "{").unwrap();
        assert!(scan().unix_seed(&cache).is_none());
    }

    #[test]
    fn signals_do_not_close_the_menu_or_restart_debounce() {
        use nix::{errno::Errno, poll::PollTimeout};
        let mut first = true;
        let delay = Duration::from_millis(1);
        let ready = wait_for_edit(delay, |timeout| {
            if std::mem::take(&mut first) {
                assert_eq!(timeout, PollTimeout::from(1_u8));
                std::thread::sleep(delay);
                Err(Errno::EINTR)
            } else {
                assert_eq!(timeout, PollTimeout::ZERO);
                Ok(1)
            }
        });
        assert!(ready.unwrap());
        assert!(!wait_for_edit(Duration::ZERO, |_| Err(Errno::EINTR)).unwrap());
        assert!(wait_for_edit(delay, |_| Err(Errno::EBADF)).is_err());
    }

    #[test]
    fn a_newer_zle_packet_interrupts_debounce_without_losing_bytes() {
        let (server, mut editor) = UnixStream::pair().unwrap();
        let mut input = BufReader::new(&server);
        let original = Some(Duration::from_secs(3));
        server.set_read_timeout(original).unwrap();
        assert!(!edit_pending(&server, Duration::ZERO).unwrap());
        writeln!(editor, "auto\t2").unwrap();
        assert!(edit_pending(&server, Duration::from_secs(1)).unwrap());
        assert!(edit_pending(&server, Duration::ZERO).unwrap());
        assert_eq!(server.read_timeout().unwrap(), original);
        let mut line = String::new();
        assert!(read_line(&mut input, &mut line).unwrap());
        assert_eq!(line, "auto\t2");
    }
}
