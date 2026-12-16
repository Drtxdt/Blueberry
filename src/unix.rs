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
mod panel;
pub use client::interact;

struct Engine {
    shell: Shell,
    settings: Config,
    catalog: Arc<Catalog>,
    index: RwLock<Arc<CommandIndex>>,
    local: context::Local,
    sources: std::sync::Mutex<sources::SessionSources>,
    environment: Arc<BTreeMap<String, String>>,
    learning: Option<Learning>,
    revisions: AtomicU64,
}
impl Engine {
    fn new(shell: Shell, settings: Config, path: &Path) -> Result<Self> {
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
            index: Default::default(),
            local: Default::default(),
            sources: Default::default(),
            environment: Arc::new(
                env::vars_os()
                    .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                    .collect(),
            ),
            learning,
            revisions: AtomicU64::new(1),
        })
    }
    fn query(&self, s: &Snapshot, cwd: &Path) -> Completion {
        let context = blueberry_parser::posix::context(&s.line, s.cursor);
        let index = self.index.read().unwrap().clone();
        let usage = self.learning.as_ref().map(Learning::snapshot);
        let (mut base, mut request) = completion::plan_window(
            &index,
            &self.catalog,
            &s.line,
            s.cursor,
            cwd,
            Some(&context),
            s.revision,
            self.local.environment(&self.environment, &context),
            self.settings.completion.fuzzy,
            self.settings.dynamic_for(&context.command),
            &self.settings.descriptions,
            true,
            completion::MenuWindow {
                usage: usage.as_deref(),
                limit: Some(self.settings.completion.max_results),
                ..Default::default()
            },
        );
        completion::apply_dialect(s.shell, &mut base, &mut request);
        if self.settings.dynamic_for(&context.command) {
            self.local.extend(s, &context, cwd, &mut base);
        }
        // Never queue a foreground menu behind an unrelated slow auto-query.
        let parts = match self.sources.try_lock() {
            Ok(mut sources) => sources.collect(&request),
            Err(_) => sources::collect_once(&request),
        };
        let mut result = completion::merge(
            base,
            &request,
            [Some(&parts[0]), Some(&parts[1])],
            usage.as_deref(),
            self.settings.completion.max_results,
            &self.settings.descriptions,
        );
        result
            .candidates
            .retain(|row| !row.insert_text.chars().any(char::is_control));
        result
    }
    fn accept(
        &self,
        s: &Snapshot,
        c: &Completion,
        row: &Candidate,
        cwd: &Path,
    ) -> Result<Snapshot> {
        let range = row.replacement.unwrap_or(Replacement {
            start: c.replace_start,
            end: c.replace_end,
        });
        let mut insert = row.insert_text.clone();
        if self.settings.completion.append_space
            && row.append_space
            && range.end == s.line.len()
            && !insert.ends_with(' ')
        {
            insert.push(' ');
        }
        let edit = s.accept(s, range, &insert)?;
        if let Some(learning) = &self.learning {
            learning.accepted(row.identity(), cwd);
        }
        Ok(edit)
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
    // ZLE can send another buffer while a provider is working. Coalesce
    // before doing more work, including while waiting for a trigger delay.
    // Do not consume bytes here: navigation and accept packets retain order.
    fn superseded(input: &mut BufReader<&UnixStream>, delay: Duration) -> Result<bool> {
        if !input.buffer().is_empty() {
            return Ok(true);
        }
        if delay.is_zero() {
            input.get_ref().set_nonblocking(true)?;
        } else {
            input.get_ref().set_read_timeout(Some(delay))?;
        }
        let pending = input.fill_buf().map(|_| true);
        if delay.is_zero() {
            input.get_ref().set_nonblocking(false)?;
        } else {
            input.get_ref().set_read_timeout(None)?;
        }
        match pending {
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Ok(false)
            }
            other => Ok(other?),
        }
    }
    fn serve(&self, stream: UnixStream) -> Result<()> {
        let mut input = BufReader::new(&stream);
        let mut out = &stream;
        let mut automatic = None;
        let mut buffer = String::new();
        while read_line(&mut input, &mut buffer)? {
            if let Some(data) = buffer.strip_prefix("names\t") {
                self.local.update(data)?;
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
                    panel::Panel::new(self, snapshot, &cwd, kind == "hub")
                        .drive(&mut input, &mut out)?;
                    return Ok(());
                }
                "auto" | "next" | "prev" | "take" if self.shell == Shell::Zsh => {
                    let mut response = String::new();
                    if kind == "auto" {
                        automatic = None;
                        let policy =
                            crate::trigger::policy(&self.settings, line, snapshot.cursor, false);
                        if policy.show && !line.trim().is_empty() {
                            if Self::superseded(&mut input, policy.delay)? {
                                continue;
                            }
                            let rows = self.query(&snapshot, &cwd);
                            if !rows.candidates.is_empty() {
                                automatic = Some((snapshot, cwd.clone(), rows, 0usize));
                            }
                        }
                    }
                    if let Some((s, root, rows, selected)) = &mut automatic
                        && line == s.line
                        && point == s.point(CursorUnit::Character)
                        && root == &cwd
                    {
                        let n = rows.candidates.len();
                        match kind {
                            "prev" => *selected = (*selected + n - 1) % n,
                            "next" => *selected = (*selected + 1) % n,
                            _ => {}
                        }
                        if kind == "take" {
                            let patch = self.accept(s, rows, &rows.candidates[*selected], &cwd)?;
                            response = format!(
                                "edit\t{}\t{}",
                                patch.point(CursorUnit::Character),
                                patch.line
                            );
                        } else {
                            let count = self.settings.ui.max_rows.clamp(1, 8);
                            let start = *selected / count * count;
                            let mut lines = vec![];
                            let en = self.settings.english(line);
                            for (i, c) in rows.candidates.iter().enumerate().skip(start).take(count)
                            {
                                let marker = if i == *selected { "›" } else { " " };
                                let label = crate::menu::sanitize_text(&c.label);
                                let description = if en {
                                    let mut translated = c.clone();
                                    crate::locale::localize(&mut translated);
                                    crate::menu::sanitize_text(&translated.description)
                                } else {
                                    crate::menu::sanitize_text(&c.description)
                                };
                                lines.push(crate::menu::truncate_to_width(
                                    &format!("{marker} {label}  {description}"),
                                    80,
                                ));
                            }
                            let key = &self.settings.unix;
                            let (detail, hub) = if en {
                                ("Details", "Workbench")
                            } else {
                                ("详情", "工作台")
                            };
                            lines.push(format!(
                                "{}/{} · {} {detail} · {} {hub}",
                                *selected + 1,
                                n,
                                key.trigger,
                                key.hub
                            ));
                            response = format!("list\t{}", lines.join("\t"));
                        }
                    }
                    out.write_all(format!("{id}\t{response}\n").as_bytes())?;
                }
                _ => anyhow::bail!("Unsupported editor request"),
            }
        }
        Ok(())
    }
}

fn read_line(reader: &mut impl BufRead, line: &mut String) -> Result<bool> {
    use std::io::Read;
    line.clear();
    let n = reader.take(131072).read_line(line)?;
    if n == 0 {
        return Ok(false);
    }
    ensure!(line.ends_with('\n'), "Too long or incomplete editor packet");
    line.pop();
    Ok(true)
}

pub fn start(
    command: &mut Command,
    dir: &Path,
    shell: Shell,
    path: Option<&Path>,
) -> Result<String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let socket = dir.join("editor.sock");
    let index_report = dir.join("index.json");
    let server = UnixListener::bind(&socket)?;
    let settings = config::load(path)?;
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
    command.env("BLUEBERRY_EDITOR_SOCKET", &socket);
    let auto = unix.automatic
        && settings.completion.auto_trigger
        && !(settings.trigger.vscode_light
            && env::var("TERM_PROGRAM").is_ok_and(|v| v.eq_ignore_ascii_case("vscode")));
    std::thread::Builder::new()
        .name("blueberry-session".into())
        .spawn(move || {
            let Ok(engine) = Engine::new(shell, settings, &catalog) else {
                eprintln!("Blueberry: cannot load completion catalog");
                return;
            };
            let engine = Arc::new(engine);
            if engine.settings.history.use_native() && engine.learning.is_some() {
                let work = engine.clone();
                std::thread::spawn(move || {
                    if let Some(learning) = &work.learning {
                        learning.set_history(crate::native_history::read(work.shell));
                    }
                });
            }
            // WSL can inherit hundreds of slow mounted Windows directories.
            // Keep native edits and the first menu independent of PATH enumeration.
            let scan = engine.clone();
            std::thread::spawn(move || {
                let started = std::time::Instant::now();
                let path = env::var_os("PATH").unwrap_or_default();
                let mut d = crate::engine::Discovery::new(&path, std::ffi::OsStr::new(""));
                let cache = config::cache_dir().join("unix-commands.json");
                let persistent =
                    cache.is_absolute() && env::split_paths(&path).all(|p| p.is_absolute());
                let seed = persistent
                    .then(|| d.unix_seed(&cache))
                    .flatten()
                    .map(Arc::new);
                if let Some(seed) = &seed {
                    *scan.index.write().unwrap() = seed.clone();
                }
                let mut last = std::time::Instant::now();
                while !d.step() {
                    if seed.is_none() && last.elapsed() >= Duration::from_millis(100) {
                        let snapshot = Arc::new(d.snapshot());
                        *scan.index.write().unwrap() = snapshot;
                        last = std::time::Instant::now();
                    }
                }
                let final_index = Arc::new(d.snapshot());
                *scan.index.write().unwrap() = final_index.clone();
                if persistent
                    && final_index.is_complete()
                    && seed
                        .as_ref()
                        .is_none_or(|old| !old.same_executables(&final_index))
                {
                    let _ = final_index.save(&cache);
                }
                // Non-sensitive, per-session discovery identity for diagnostics.
                // Publish only after a fresh scan. Never persist query text.
                let state = serde_json::json!({
                    "seed": seed.is_some(), "complete": final_index.is_complete(),
                    "commands": final_index.len(),
                    "scan_ms": started.elapsed().as_secs_f64()*1000.0
                });
                let tmp = index_report.with_extension("tmp");
                if std::fs::write(&tmp, state.to_string()).is_ok() {
                    let _ = std::fs::rename(tmp, index_report);
                }
            });
            for stream in server.incoming().flatten() {
                if Arc::strong_count(&engine) > 8 {
                    continue;
                }
                let worker = engine.clone();
                std::thread::spawn(move || {
                    let _ = worker.serve(stream);
                });
            }
        })?;
    let source = match shell {
        Shell::Bash => include_str!("../shell/adapters/enhanced.bash"),
        Shell::Zsh => include_str!("../shell/adapters/enhanced.zsh"),
        Shell::Fish => include_str!("../shell/adapters/enhanced.fish"),
        _ => anyhow::bail!("No enhanced adapter for this shell"),
    };
    Ok(source
        .replace("@TRIGGER@", &trigger.to_string())
        .replace("@HUB@", &hub.to_string())
        .replace("@AUTO@", if auto { "1" } else { "0" }))
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn a_newer_zle_packet_interrupts_debounce_without_losing_bytes() {
        let (server, mut editor) = UnixStream::pair().unwrap();
        let mut input = BufReader::new(&server);
        assert!(!Engine::superseded(&mut input, Duration::ZERO).unwrap());
        writeln!(editor, "auto\t2").unwrap();
        assert!(Engine::superseded(&mut input, Duration::from_secs(1)).unwrap());
        assert!(server.read_timeout().unwrap().is_none());
        let mut line = String::new();
        assert!(read_line(&mut input, &mut line).unwrap());
        assert_eq!(line, "auto\t2");
    }
}
