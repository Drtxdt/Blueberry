//! Names, never definitions, values or process arguments. No shell is used to
//! inspect the local system. Cache keys contain no input text.
use super::*;
use crate::model::{CandidateKind, InputContext};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    sync::{Mutex, atomic::AtomicBool},
    time::Instant,
};

type NameCache = BTreeMap<&'static str, (Instant, Arc<Vec<String>>)>;
#[derive(Default)]
pub(super) struct Local {
    cache: Arc<Mutex<NameCache>>,
    names: Mutex<Vec<(&'static str, String)>>,
}

fn safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && !s.starts_with("_bb_")
        && !s.starts_with("_blueberry")
        && !s.starts_with("__blueberry")
        && s.chars()
            .all(|c| c.is_alphanumeric() || "_+.@-:".contains(c))
}

// Use the same four fields as the automatic editor. Validate whole names
// before joining with spaces: an invalid row must never create two commands.
pub(super) fn session_names(raw: &str, exported: impl Iterator<Item = String>) -> String {
    const LIMIT: usize = 98_304;
    let mut packet = String::with_capacity(raw.len().min(LIMIT));
    let mut sections = raw.split('\0');
    for remaining_tabs in (1..=3).rev() {
        let section = sections.next().unwrap_or_default();
        for name in section.lines().filter(|s| safe(s)).take(512) {
            if packet.len() + name.len() + 1 + remaining_tabs > LIMIT {
                break;
            }
            packet.push_str(name);
            packet.push(' ');
        }
        packet.push('\t');
    }
    for name in exported
        .filter(|s| {
            safe(s) && crate::environment::safe_name(s) && crate::paths::simple_environment_name(s)
        })
        .take(512)
    {
        if packet.len() + name.len() + 1 > LIMIT {
            break;
        }
        packet.push_str(&name);
        packet.push(' ');
    }
    packet
}

fn choice(c: &InputContext) -> Option<(&'static str, &'static str)> {
    if c.command_position || c.suppressed || c.prefix.starts_with('-') {
        return None;
    }
    let last = c.arguments.last().map_or("", String::as_str);
    match (c.command.as_str(), last) {
        (
            "systemctl",
            "start" | "restart" | "reload" | "stop" | "status" | "cat" | "show" | "enable"
            | "disable" | "is-active" | "is-enabled" | "edit" | "list-dependencies",
        )
        | ("journalctl", "--unit" | "-u") => Some(("units", "本机 systemd 单元")),
        ("apt" | "apt-get", "show" | "remove" | "purge" | "reinstall" | "install")
        | ("apt-cache", "policy" | "show" | "depends" | "rdepends")
        | ("dpkg" | "dpkg-query", "-s" | "-L" | "--status" | "--listfiles") => {
            Some(("packages", "本机已安装的包"))
        }
        ("pgrep" | "pkill", "" | "-x" | "-a" | "--exact") => Some(("processes", "本机进程名")),
        ("tmux", "-t") if env::var_os("TMUX").is_some() => Some(("sessions", "tmux 会话")),
        ("cmake", "--build" | "--install") => Some(("build", "CMake 构建目录")),
        _ => None,
    }
}
fn gather(kind: &str, cwd: &Path) -> Vec<String> {
    let start = Instant::now();
    let mut set = BTreeSet::new();
    let mut add = |name: &str| {
        if safe(name) && set.len() < 8192 {
            set.insert(name.to_owned());
        }
    };
    if kind == "packages" {
        if let Ok(file) = fs::File::open("/var/lib/dpkg/status") {
            let mut bytes = Vec::new();
            if file.take(8 * 1024 * 1024).read_to_end(&mut bytes).is_ok() {
                for entry in String::from_utf8_lossy(&bytes).split("\n\n").take(12000) {
                    if start.elapsed() > Duration::from_millis(40) {
                        break;
                    }
                    if let Some(pkg) = entry
                        .lines()
                        .next()
                        .and_then(|s| s.strip_prefix("Package: "))
                        && entry.lines().any(|line| {
                            line.starts_with("Status: ") && line.ends_with(" ok installed")
                        })
                    {
                        add(pkg)
                    }
                }
            }
        }
    } else if kind == "sessions" {
        if let Ok(out) = crate::bounded_process::capture(
            Path::new("/usr/bin/tmux"),
            &[
                "list-sessions".into(),
                "-F".into(),
                "#{session_name}".into(),
            ],
            Path::new("/"),
            &AtomicBool::new(false),
        ) {
            for name in String::from_utf8_lossy(&out.stdout).lines().take(256) {
                add(name)
            }
        }
    } else {
        let dirs = match kind {
            "units" => vec![
                Path::new("/etc/systemd/system"),
                Path::new("/usr/lib/systemd/system"),
                Path::new("/lib/systemd/system"),
            ],
            "build" => vec![cwd],
            _ => vec![Path::new("/proc")],
        };
        for dir in dirs {
            let Ok(items) = fs::read_dir(dir) else {
                continue;
            };
            for item in items.flatten().take(4096) {
                if start.elapsed() > Duration::from_millis(25) {
                    break;
                }
                let Ok(name) = item.file_name().into_string() else {
                    continue;
                };
                match kind {
                    "build"
                        if item.file_type().is_ok_and(|t| t.is_dir())
                            && item.path().join("CMakeCache.txt").is_file() =>
                    {
                        add(&name)
                    }
                    "units"
                        if [".service", ".socket", ".timer", ".mount", ".target"]
                            .iter()
                            .any(|&s| name.ends_with(s)) =>
                    {
                        add(&name)
                    }
                    "processes" if name.bytes().all(|c| c.is_ascii_digit()) => {
                        if let Ok(comm) = fs::read_to_string(item.path().join("comm")) {
                            add(comm.trim_end())
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    set.into_iter().collect()
}

impl Local {
    // A manual menu may run inside an automatic editor. Its widget can
    // add and remove functions within one prompt. Share provider caches,
    // but never publish these temporary names to the automatic worker.
    pub fn for_panel(&self, raw: &str) -> Result<Self> {
        let local = Self {
            cache: self.cache.clone(),
            names: Mutex::default(),
        };
        local.shell(raw)?;
        Ok(local)
    }

    pub fn shell(&self, raw: &str) -> Result<()> {
        let sections = raw.split('\t');
        ensure!(sections.clone().count() == 4, "Invalid shell names");
        let groups = ["alias", "function", "builtin", "env"]
            .into_iter()
            .zip(sections);
        // F6 sends a fresh snapshot. Only an exact match with every validated
        // (group, name) can skip validation. Never retain the raw packet.
        let mut names = self.names.lock().unwrap();
        if groups
            .clone()
            .flat_map(|(group, section)| section.split_ascii_whitespace().map(move |s| (group, s)))
            .eq(names.iter().map(|(group, name)| (*group, name.as_str())))
        {
            return Ok(());
        }
        let mut count = 0;
        for (group, section) in groups {
            for name in section
                .split_ascii_whitespace()
                .filter(|s| safe(s))
                .take(1024)
            {
                if group != "env"
                    || crate::environment::safe_name(name)
                        && crate::paths::simple_environment_name(name)
                {
                    if let Some((kind, label)) = names.get_mut(count) {
                        *kind = group;
                        if label != name {
                            name.clone_into(label);
                        }
                    } else {
                        names.push((group, name.into()));
                    }
                    count += 1;
                }
            }
        }
        names.truncate(count);
        Ok(())
    }
    pub fn environment(
        &self,
        base: &Arc<BTreeMap<String, String>>,
        ctx: &InputContext,
    ) -> Arc<BTreeMap<String, String>> {
        if !ctx.prefix.contains('$') && ctx.command != "export" {
            return base.clone();
        }
        let names = self.names.lock().unwrap();
        if names.is_empty() {
            return base.clone();
        }
        Arc::new(
            names
                .iter()
                .filter(|(k, _)| *k == "env")
                .map(|(_, n)| (n.clone(), base.get(n).cloned().unwrap_or_default()))
                .collect(),
        )
    }
    pub fn extend(&self, s: &Snapshot, ctx: &InputContext, cwd: &Path, rows: &mut Completion) {
        if ctx.suppressed || ctx.prefix.contains('$') {
            return;
        }
        // A shell alias, function or builtin shadows the corresponding
        // executable. Keep a single, editable candidate in resolution order.
        let matches = |name: &str| {
            name.starts_with(&ctx.prefix)
                || s.shell.powershell()
                    && name
                        .get(..ctx.prefix.len())
                        .is_some_and(|p| p.eq_ignore_ascii_case(&ctx.prefix))
        };
        let mut add = |name: &str, desc: &str, kind: CandidateKind, source: &str| {
            if !matches(name) {
                return;
            }
            rows.candidates.push(Candidate {
                label: name.into(),
                id: format!("{source}:{name}"),
                insert_text: crate::invocation::literal(
                    name,
                    crate::command::literal_mode(s.shell),
                ),
                description: desc.into(),
                kind,
                source: source.to_owned(),
                append_space: true,
                ..Default::default()
            })
        };
        if ctx.command_position {
            let names = self.names.lock().unwrap();
            let mut seen = BTreeSet::new();
            let winners: Vec<_> = names
                .iter()
                .filter(|(kind, name)| *kind != "env" && matches(name) && seen.insert(name))
                .collect();
            for (k, name) in winners {
                match *k {
                    "builtin" => add(
                        name,
                        "Shell 内建命令",
                        CandidateKind::Command,
                        "shell.builtin",
                    ),
                    "alias" => add(name, "会话别名", CandidateKind::Alias, "shell.alias"),
                    "function" => add(name, "会话函数", CandidateKind::Function, "shell.function"),
                    _ => {}
                }
            }
            rows.candidates
                .retain(|c| c.source.starts_with("shell.") || !seen.contains(&c.label));
        } else if let Some((kind, desc)) = choice(ctx) {
            let cache = self.cache.lock().unwrap();
            let ttl = if kind == "packages" { 30 } else { 2 };
            let hit = cache
                .get(kind)
                .filter(|(t, _)| t.elapsed() < Duration::from_secs(ttl))
                .map(|v| v.1.clone());
            drop(cache);
            let values = hit.unwrap_or_else(|| {
                let data = Arc::new(gather(kind, cwd));
                if kind != "build" {
                    self.cache
                        .lock()
                        .unwrap()
                        .insert(kind, (Instant::now(), data.clone()));
                }
                data
            });
            for name in values
                .iter()
                .filter(|n| n.starts_with(&ctx.prefix))
                .take(256)
            {
                add(name, desc, CandidateKind::Value, kind)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_names_are_transferred_and_contexts_are_scoped() {
        let packet = session_names(
            "space name\nll\n-p\0hello\nfoo;bad\nbad\tfield\n中文工具\0cd\0extra",
            ["JAVA_HOME", "bad\tkey", "bad key", "KEY=value"]
                .map(String::from)
                .into_iter(),
        );
        assert_eq!(packet, "ll \thello 中文工具 \tcd \tJAVA_HOME ");
        let local = Local::default();
        local.shell(&packet).unwrap();
        let names = local.names.lock().unwrap().clone();
        assert_eq!(names.len(), 5);
        assert!(
            names.contains(&("alias", "ll".into()))
                && names.contains(&("function", "hello".into()))
        );
        assert!(
            !names
                .iter()
                .any(|(_, v)| v.contains("bad") || v == "-p" || v == "space name")
        );
        for (line, kind) in [
            ("systemctl status ", "units"),
            ("journalctl -u ", "units"),
            ("cmake --build ", "build"),
            ("pgrep ", "processes"),
            ("apt remove ", "packages"),
            ("apt update ", ""),
            ("systemctl --user ", ""),
        ] {
            let c = blueberry_parser::posix::context(line, line.len());
            assert_eq!(choice(&c).map(|v| v.0).unwrap_or_default(), kind);
        }
        let tmp = tempfile::tempdir().unwrap();
        let build = tmp.path().join("build");
        std::fs::create_dir(&build).unwrap();
        std::fs::write(build.join("CMakeCache.txt"), "").unwrap();
        assert_eq!(gather("build", tmp.path()), vec!["build"]);
    }

    #[test]
    fn repeated_manual_names_replace_groups_without_reusing_stale_entries() {
        let local = Local::default();
        let original = "aa\tfruit berry\tcd\tHOME";
        local.shell(original).unwrap();
        let first = local.names.lock().unwrap()[0].1.as_ptr();
        local.shell(original).unwrap();
        assert_eq!(local.names.lock().unwrap()[0].1.as_ptr(), first);
        assert!(local.shell("bad\tfields").is_err());
        assert_eq!(local.names.lock().unwrap().len(), 5);
        local.shell("\taa fruit\t\tBAD=value").unwrap();
        assert_eq!(
            *local.names.lock().unwrap(),
            [("function", "aa".into()), ("function", "fruit".into())]
        );
        local.shell("\t\t\t").unwrap();
        assert!(local.names.lock().unwrap().is_empty());
    }

    #[test]
    fn manual_names_revalidate_a_name_when_its_group_changes() {
        let local = Local::default();
        local.shell("\tfoo-bar same\t\tHOME").unwrap();
        local.shell("\tfoo-bar  same \t\tHOME ").unwrap();
        local.shell("\t\t\tfoo-bar same HOME").unwrap();
        assert_eq!(
            *local.names.lock().unwrap(),
            [("env", "same".into()), ("env", "HOME".into())]
        );
        local.shell("\t\t\tsame").unwrap();
        assert_eq!(*local.names.lock().unwrap(), [("env", "same".into())]);
    }

    #[test]
    fn panel_names_cannot_replace_the_automatic_editor_snapshot() {
        let editor = Local::default();
        editor.shell("\tapricot\tcd\tHOME").unwrap();
        let panel = editor.for_panel("\tplum\tcd\tPATH").unwrap();
        assert!(Arc::ptr_eq(&panel.cache, &editor.cache));
        assert!(editor.for_panel("incomplete").is_err());
        assert_eq!(editor.names.lock().unwrap()[0].1, "apricot");
        assert_eq!(editor.names.lock().unwrap()[2].1, "HOME");
        editor.shell("\tpear\tcd\tHOME").unwrap();
        assert_eq!(panel.names.lock().unwrap()[0].1, "plum");
        assert_eq!(panel.names.lock().unwrap()[2].1, "PATH");
    }

    #[test]
    fn manual_names_bound_each_group_and_preserve_message_framing() {
        assert_eq!(session_names("", std::iter::empty()), "\t\t\t");
        let group = format!("{}\n", "x".repeat(128)).repeat(520);
        let raw = format!("{group}\0{group}\0{group}");
        let packet = session_names(&raw, std::iter::once("HOME".to_owned()));
        assert!(packet.len() <= 98_304);
        assert_eq!(packet.split('\t').count(), 4);
        assert_eq!(
            packet
                .split('\t')
                .next()
                .unwrap()
                .split_whitespace()
                .count(),
            512
        );
        let local = Local::default();
        local.shell(&packet).unwrap();
        assert!(
            local
                .names
                .lock()
                .unwrap()
                .iter()
                .all(|(_, name)| name.len() == 128 || name == "HOME")
        );
    }
}
