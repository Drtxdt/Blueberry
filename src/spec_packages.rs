//! A package is exactly one SDK document. Installed metadata is a comment
//! in that same file, so atomic replacement cannot separate it from the body.
use crate::{
    config::Config,
    sdk,
    spec_catalog::{self, Catalog},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const BUILTINS: &[(&str, &str)] = &[
    ("git", include_str!("../specs/packages/git.toml")),
    ("cargo", include_str!("../specs/packages/cargo.toml")),
    ("uv", include_str!("../specs/packages/uv.toml")),
    (
        "dev-tools",
        include_str!("../examples/specs/dev-tools.toml"),
    ),
];
const MARK: &str = "# blueberry-package-v1 ";
const LIMIT: usize = 2 * 1024 * 1024;
fn digest(b: &str) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
}
fn path(dir: &Path, n: &str, ext: &str) -> PathBuf {
    dir.join(format!("bbpkg-{n}.{ext}"))
}

#[derive(Serialize, Deserialize, Clone)]
struct Meta {
    name: String,
    version: String,
    source: String,
    sha256: String,
}
struct Package {
    meta: Meta,
    body: String,
}
impl Package {
    fn parse(body: String, source: String) -> Result<Self> {
        ensure!(
            body.len() <= LIMIT && !body.starts_with(MARK),
            "Invalid or oversized package"
        );
        let doc = toml::from_str::<toml::Value>(&body)?;
        let name = doc
            .get("name")
            .and_then(|x| x.as_str())
            .context("Missing package name")?
            .to_owned();
        let version = doc
            .get("version")
            .and_then(|x| x.as_str())
            .context("Missing package version")?
            .to_owned();
        ensure!(
            valid(&name)
                && version.len() <= 64
                && version.starts_with(|c: char| c.is_ascii_digit())
                && version
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c)),
            "Invalid package name or version"
        );
        ensure!(
            doc.get("schema_version").and_then(|v| v.as_integer()) == Some(1),
            "Incompatible schema"
        );
        ensure!(
            doc.get("nodes")
                .and_then(|v| v.as_array())
                .is_some_and(|v| !v.is_empty()),
            "Missing contexts"
        );
        Ok(Self {
            meta: Meta {
                name,
                version,
                source,
                sha256: digest(&body),
            },
            body,
        })
    }
    fn bytes(&self) -> Result<Vec<u8>> {
        let data = format!(
            "{MARK}{}\n{}",
            serde_json::to_string(&self.meta)?,
            self.body
        );
        ensure!(data.len() <= LIMIT, "Package exceeds 2 MiB");
        Ok(data.into_bytes())
    }
    fn read(p: &Path, n: &str) -> Result<Self> {
        let text = sdk::read_spec(p)?;
        let (head, data) = text.split_once('\n').context("Unmanaged file")?;
        let m: Meta = serde_json::from_str(head.strip_prefix(MARK).context("Unmanaged file")?)?;
        let pack = Self::parse(data.into(), m.source)?;
        ensure!(
            m.sha256 == pack.meta.sha256
                && pack.meta.name == n
                && pack.meta.version == m.version
                && m.name == n,
            "Package changed on disk. Keep your edits and resolve manually."
        );
        Ok(pack)
    }
}
pub(crate) fn verified(p: &Path) -> std::io::Result<String> {
    let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    if let Some(n) = name.strip_prefix("bbpkg-") {
        return Package::read(p, n)
            .map(|p| p.body)
            .map_err(|e| std::io::Error::other(e.to_string()));
    }
    sdk::read_spec(p)
}

fn fetch(url: &str, pinned: Option<&str>) -> Result<Package> {
    let sha = pinned.context("Remote packages require --sha256")?;
    ensure!(
        sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid SHA-256"
    );
    ensure!(
        url.starts_with("https://")
            && !url.contains(['@', '?', '#', '\\'])
            && url.len() < 2048
            && !url.chars().any(|c| c.is_whitespace() || c.is_control()),
        "Use a public HTTPS URL without credentials or query parameters"
    );
    #[cfg(windows)]
    let curl = PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot")?)
        .join("System32/curl.exe");
    #[cfg(not(windows))]
    let curl = "/usr/bin/curl";
    let file = tempfile::NamedTempFile::new()?;
    let status = Command::new(curl)
        .args([
            "-q",
            "-fsS",
            "--proto",
            "=https",
            "--max-filesize",
            "2097152",
            "--max-time",
            "12",
            "--connect-timeout",
            "5",
            "--globoff",
            "--url",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(file.reopen()?)
        .status()?;
    ensure!(
        status.success(),
        "Download failed, existing package preserved"
    );
    let body = sdk::read_spec(file.path())?;
    ensure!(digest(&body).eq_ignore_ascii_case(sha), "SHA-256 mismatch");
    Package::parse(body, url.into())
}
fn resolve(source: &str, pin: Option<&str>) -> Result<Package> {
    if source.starts_with("https://") {
        return fetch(source, pin);
    }
    let mut p = if let Some((_, body)) = BUILTINS.iter().find(|(n, _)| n == &source) {
        Package::parse((*body).into(), "builtin".into())?
    } else {
        let f = Path::new(source);
        ensure!(
            f.extension().is_some_and(|s| s == "toml"),
            "Unknown package. Use specs search or specify a local .toml file"
        );
        Package::parse(sdk::read_spec(f)?, f.canonicalize()?.display().to_string())?
    };
    if let Some(sha) = pin {
        ensure!(p.meta.sha256.eq_ignore_ascii_case(sha), "SHA-256 mismatch")
    }
    if p.meta.source.len() > 2048 {
        p.meta.source = "local".into()
    }
    Ok(p)
}

fn atomic(dest: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(dest)?;
    } else {
        temp.persist_noclobber(dest)?;
    }
    Ok(())
}
fn claims(text: &str) -> Result<BTreeSet<String>> {
    let doc = toml::from_str::<toml::Value>(text)?;
    let mut claims = BTreeSet::new();
    for node in doc
        .get("nodes")
        .and_then(|n| n.as_array())
        .into_iter()
        .flatten()
    {
        if let Some(p) = node.get("path").and_then(|x| x.as_str()) {
            ensure!(
                claims.insert(p.to_ascii_lowercase()),
                "Duplicate context {p}"
            );
        }
    }
    if let Some(map) = doc.get("aliases").and_then(|n| n.as_table()) {
        for (canonical, items) in map {
            for entry in items
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str())
            {
                if canonical.eq_ignore_ascii_case(entry) {
                    continue;
                }
                ensure!(
                    Catalog::builtin().canonical_command(entry).is_none()
                        && claims.insert(entry.to_ascii_lowercase()),
                    "Alias conflict: {entry}"
                );
            }
        }
    }
    Ok(claims)
}
fn check(dir: &Path, p: &Package) -> Result<()> {
    let stage = tempfile::tempdir()?;
    let claims_here = claims(&p.body)?;
    let own = path(dir, &p.meta.name, "toml");
    for e in fs::read_dir(dir)? {
        let f = e?.path();
        if f == own
            || !f
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
        {
            continue;
        }
        let content = verified(&f)?;
        let other = claims(&content)?;
        if let Some(conflict) = claims_here.intersection(&other).next() {
            bail!("Package conflict with {} at {conflict}", f.display())
        }
        fs::write(stage.path().join(f.file_name().unwrap()), content)?;
    }
    let staged = stage.path().join(own.file_name().unwrap());
    fs::write(&staged, p.bytes()?)?;
    spec_catalog::sdk_check(&staged, false)?;
    let doc = toml::from_str::<toml::Value>(&p.body)?;
    if doc.get("tests").is_some() {
        spec_catalog::sdk_check(&staged, true)?;
    }
    let report = Catalog::check_dir(stage.path())?;
    ensure!(
        report.is_valid()
            && Catalog::load_user_dir(stage.path())?
                .diagnostics()
                .is_empty(),
        "Combined catalog rejected the package"
    );
    Ok(())
}
#[derive(Clone, Copy)]
pub enum Op {
    Add,
    Update,
    Enable,
    Disable,
    Remove,
    Rollback,
}
fn installed(dir: &Path) -> Result<BTreeMap<String, bool>> {
    let mut map = BTreeMap::new();
    if dir.try_exists()? {
        for f in fs::read_dir(dir)? {
            let f = f?.path();
            if let Some(n) = f
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("bbpkg-"))
                .filter(|s| valid(s))
                && let Some(ext @ ("toml" | "disabled")) = f.extension().and_then(|s| s.to_str())
            {
                ensure!(
                    map.insert(n.to_owned(), ext == "toml").is_none(),
                    "Duplicate package {n}"
                );
            }
        }
    }
    Ok(map)
}
pub fn catalog(dir: &Path, query: &str, detail: bool) -> Result<String> {
    let mut list = installed(dir)?;
    let mut out = String::new();
    let mut names = list.keys().cloned().collect::<BTreeSet<_>>();
    names.extend(BUILTINS.iter().map(|p| p.0.into()));
    for name in names {
        let state = list.remove(&name);
        let p = if let Some(enabled) = state {
            Package::read(
                &path(dir, &name, if enabled { "toml" } else { "disabled" }),
                &name,
            )?
        } else {
            resolve(&name, None)?
        };
        if if detail {
            name != query
        } else {
            !format!("{name} {}", p.body)
                .to_lowercase()
                .contains(&query.to_lowercase())
        } {
            continue;
        }
        let state = match state {
            Some(true) => "enabled",
            Some(false) => "disabled",
            None => "available",
        };
        out.push_str(&format!("{name}  {}  {state}", p.meta.version));
        if detail {
            out.push_str(&format!(
                "\nsource  {}\nsha256  {}\nschema  1\ncontexts  {}",
                crate::menu::sanitize_text(&p.meta.source),
                p.meta.sha256,
                claims(&p.body)?.len()
            ));
        }
        out.push('\n');
    }
    ensure!(!detail || !out.is_empty(), "Package not found");
    Ok(out)
}

pub fn change(
    dir: &Path,
    op: Op,
    target: Option<&str>,
    source: Option<&str>,
    sha: Option<&str>,
) -> Result<()> {
    fs::create_dir_all(dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(".packages.lock"))?;
    lock.try_lock()
        .context("Another package transaction is active")?;
    let installed = installed(dir)?;
    let pending = if matches!(op, Op::Add) {
        Some(resolve(target.context("Missing source")?, sha)?)
    } else {
        None
    };
    let mut names = Vec::new();
    if let Some(p) = &pending {
        names.push(p.meta.name.clone())
    } else if let Some(n) = target {
        ensure!(valid(n), "Invalid package name");
        names.push(n.into())
    } else {
        ensure!(
            matches!(op, Op::Update) && source.is_none() && sha.is_none(),
            "Specify the package to update from a new source"
        );
        names.extend(installed.keys().cloned());
    }
    for n in names {
        let current = installed.get(&n).copied();
        let active = path(dir, &n, "toml");
        let disabled = path(dir, &n, "disabled");
        let previous = path(dir, &n, "previous");
        let dest = if current == Some(false) {
            &disabled
        } else {
            &active
        };
        if let Some(p) = &pending {
            ensure!(
                current.is_none() && !previous.try_exists()?,
                "Already installed or backup exists"
            );
            check(dir, p)?;
            atomic(dest, &p.bytes()?, false)?;
            continue;
        }
        let enabled = current.context("Package not installed")?;
        let old = Package::read(dest, &n)?;
        match op {
            Op::Enable | Op::Disable => {
                if enabled != matches!(op, Op::Enable) {
                    if !enabled {
                        check(dir, &old)?;
                    }
                    let to = if enabled { &disabled } else { &active };
                    ensure!(!to.try_exists()?, "Destination occupied");
                    fs::rename(dest, to)?;
                }
            }
            Op::Remove => {
                if previous.try_exists()? {
                    Package::read(&previous, &n)?;
                    fs::remove_file(&previous)?;
                }
                fs::remove_file(dest)?;
            }
            Op::Rollback => {
                let p = Package::read(&previous, &n)?;
                check(dir, &p)?;
                atomic(dest, &p.bytes()?, true)?;
                fs::remove_file(previous)?;
            }
            Op::Update => {
                let new = if let Some(src) = source {
                    resolve(src, sha)?
                } else if old.meta.source == "builtin" {
                    resolve(&n, sha)?
                } else if target.is_some() {
                    bail!(
                        "Pass --from with a local file or HTTPS URL and --sha256 for a remote file"
                    )
                } else {
                    println!("{n}  skipped (requires --from)");
                    continue;
                };
                ensure!(new.meta.name == n, "Package name mismatch");
                if new.meta.sha256 == old.meta.sha256 {
                    continue;
                }
                ensure!(
                    new.meta.version != old.meta.version,
                    "Changed package must declare a new version"
                );
                check(dir, &new)?;
                if previous.try_exists()? {
                    Package::read(&previous, &n)?;
                }
                atomic(&previous, &old.bytes()?, true)?;
                atomic(dest, &new.bytes()?, true)?;
            }
            Op::Add => unreachable!(),
        }
    }
    Ok(())
}

/// Explicit actions only. Enter opens details, never installs or launches software.
pub fn manage(dir: &Path, config: &Config) -> Result<()> {
    use crossterm::{
        event::{self, Event, KeyCode, KeyModifiers},
        terminal,
    };
    ensure!(
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
        "Interactive terminal required"
    );
    let _guard = crate::terminal_ui::ScreenGuard::enter(false)?;
    let mut selected = 0usize;
    let mut status = String::new();
    let mut confirming = false;
    let mut query = String::new();
    loop {
        let rows = catalog(dir, &query, false)?
            .lines()
            .map(|s| crate::model::Candidate {
                label: s.into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        selected = selected.min(rows.len().saturating_sub(1));
        let name = rows
            .get(selected)
            .and_then(|c| c.label.split_whitespace().next());
        let (cols, height) = terminal::size()?;
        let width = cols.saturating_sub(1);
        let frame = crate::menu::panel(
            &rows,
            Some(selected),
            &query,
            width,
            height.saturating_sub(6).into(),
            config,
        );
        let mut out = std::io::stdout().lock();
        write!(
            out,
            "\x1b[H\x1b[JBlueberry  /  Specs  ›  {}\r\n",
            crate::menu::truncate_to_width(&query, width.saturating_sub(25).into())
        )?;
        crate::terminal_ui::write_frame(&mut out, 1, &frame)?;
        let hint = if confirming {
            "Enter  Remove package  /  Esc  Cancel"
        } else {
            "Enter Info   F2 Add / Toggle   F3 Update   F4 Rollback   Del Remove   Esc Back"
        };
        write!(
            out,
            "\r\n{}\r\n{}",
            crate::menu::truncate_to_width(hint, width.into()),
            crate::menu::truncate_to_width(&crate::menu::sanitize_text(&status), width.into())
        )?;
        out.flush()?;
        drop(out);
        let Event::Key(k) = event::read()? else {
            continue;
        };
        if k.is_release() {
            continue;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            break;
        }
        let remove = confirming;
        confirming = false;
        match k.code {
            KeyCode::Esc if !remove => break,
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Down => selected += 1,
            KeyCode::Backspace => {
                query.pop();
                selected = 0
            }
            KeyCode::Char(c) if !c.is_control() && query.len() < 64 => {
                query.push(c);
                selected = 0
            }
            KeyCode::Delete if name.is_some() => confirming = true,
            KeyCode::Enter if !remove => {
                if let Some(n) = name {
                    status = catalog(dir, n, true)?.replace('\n', "  ")
                }
            }
            KeyCode::Enter | KeyCode::F(2..=4) if name.is_some() => {
                let n = name.unwrap();
                let op = match k.code {
                    KeyCode::Enter => Op::Remove,
                    KeyCode::F(3) => Op::Update,
                    KeyCode::F(4) => Op::Rollback,
                    _ => match installed(dir)?.get(n) {
                        Some(true) => Op::Disable,
                        Some(false) => Op::Enable,
                        None => Op::Add,
                    },
                };
                status = change(dir, op, Some(n), None, None)
                    .map(|_| format!("OK  {n}"))
                    .unwrap_or_else(|e| e.to_string());
            }
            _ => {}
        }
    }
    Ok(())
}
