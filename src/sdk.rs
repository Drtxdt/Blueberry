//! Declarative, project-relative spec providers. No user-provided code or commands.
use crate::{
    model::CandidateKind,
    providers::{ProjectQuery, ProviderCandidate, ProviderResult},
};
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const BYTE_LIMIT: u64 = 256 * 1024;
const MAX_ROWS: usize = 128;
const TIME_LIMIT: Duration = Duration::from_millis(40);

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Json,
    Toml,
    Directory,
    Builtin,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub extension: String,
    #[serde(default)]
    pub builtin: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Case {
    pub line: String,
    pub expect: Vec<String>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

fn safe_path(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 240
        && !raw.contains(['\\', ':', '$', '*', '?', '<', '>', '|', '"'])
        && !raw.chars().any(char::is_control)
        && raw.split('/').count() <= 10
        && raw.split('/').all(|c| {
            let stem = c
                .split('.')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();
            !c.is_empty()
                && !c.ends_with(['.', ' '])
                && !matches!(
                    stem.as_str(),
                    "CON" | "AUX" | "NUL" | "PRN" | "CONIN$" | "CONOUT$"
                )
                && !((stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.chars().count() == 4)
        })
}
impl Definition {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.name
                .strip_prefix("local.")
                .is_some_and(|id| !id.is_empty()
                    && id.len() <= 64
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))),
            "数据源名称格式为 local.<id>"
        );
        if self.kind == Kind::Builtin {
            ensure!(
                self.path.is_empty()
                    && self.key.is_empty()
                    && self.extension.is_empty()
                    && matches!(
                        self.builtin.as_str(),
                        "git.branches"
                            | "git.refs"
                            | "git.worktrees"
                            | "cargo.features"
                            | "cargo.packages"
                            | "npm.scripts"
                            | "pnpm.scripts"
                            | "docker.compose.service"
                    ),
                "仅允许审核过的本地提供器"
            );
        } else {
            ensure!(
                safe_path(&self.path) && self.builtin.is_empty(),
                "只能使用项目内相对路径"
            );
            match self.kind {
                Kind::Directory => ensure!(
                    self.key.is_empty()
                        && self.extension.len() <= 20
                        && self
                            .extension
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                    "扩展名不含点号"
                ),
                _ => ensure!(
                    self.extension.is_empty()
                        && self.key.len() <= 180
                        && self.key.split('.').count() <= 8
                        && self
                            .key
                            .split('.')
                            .all(|k| !k.is_empty() && !k.chars().any(char::is_control)),
                    "需要有效的 key，最多 8 层"
                ),
            }
        }
        Ok(())
    }
}
impl Case {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.line.is_empty()
                && self.line.len() <= 1024
                && !self.expect.is_empty()
                && self.expect.len() <= MAX_ROWS
                && self.files.len() <= 16
                && self
                    .files
                    .iter()
                    .all(|(k, v)| safe_path(k) && v.len() <= BYTE_LIMIT as usize),
            "用例的命令、预期值或夹具路径无效"
        );
        Ok(())
    }
}
fn linked(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}
fn local(cwd: &Path) -> Result<PathBuf> {
    let root = std::path::absolute(cwd)?;
    let text = root.to_string_lossy();
    ensure!(
        !text.starts_with("\\\\") && !text.starts_with("//"),
        "不读取网络目录"
    );
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let drive: Vec<u16> = root
            .ancestors()
            .last()
            .unwrap()
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        // SAFETY: a live, NUL-terminated drive root is passed for this call only.
        let typ = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(drive.as_ptr()) };
        ensure!(matches!(typ, 2 | 3 | 6), "不读取网络驱动器");
    }
    ensure!(
        !linked(&fs::symlink_metadata(&root)?),
        "项目根目录不能是链接"
    );
    Ok(root)
}
fn checked(root: &Path, raw: &str) -> Result<PathBuf> {
    ensure!(safe_path(raw), "无效相对路径");
    let mut path = root.to_owned();
    for c in raw.split('/') {
        path.push(c);
        ensure!(!linked(&fs::symlink_metadata(&path)?), "拒绝链接或重解析点");
    }
    ensure!(
        path.canonicalize()?.starts_with(root.canonicalize()?),
        "路径越过项目边界"
    );
    Ok(path)
}

fn budget(cancel: &AtomicBool, started: Instant) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "请求已取消");
    ensure!(started.elapsed() < TIME_LIMIT, "读取超过 40 毫秒预算");
    Ok(())
}
type Cached = (Definition, [u8; 32], Vec<String>);
thread_local! {
    static CACHE:RefCell<VecDeque<Cached>>=const {RefCell::new(VecDeque::new())};
}
fn valid_item(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn values(
    def: &Definition,
    path: &Path,
    cancel: &AtomicBool,
    start: Instant,
) -> Result<Vec<String>> {
    ensure!(fs::metadata(path)?.is_file(), "只读取普通文件");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(BYTE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= BYTE_LIMIT as usize, "清单超过 256 KiB");
    budget(cancel, start)?;
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    if let Some(hit) = CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(d, h, _)| d == def && h == &hash)
            .map(|(_, _, v)| v.clone())
    }) {
        return Ok(hit);
    }
    let mut keys: Vec<String> = match def.kind {
        Kind::Json => {
            let doc: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("JSON 格式有误"))?;
            let node = def
                .key
                .split('.')
                .try_fold(&doc, |v, k| v.get(k))
                .and_then(|n| n.as_object())
                .ok_or_else(|| anyhow::anyhow!("未找到 JSON 对象"))?;
            node.keys()
                .filter(|k| valid_item(k))
                .take(MAX_ROWS)
                .cloned()
                .collect()
        }
        Kind::Toml => {
            let doc: toml::Value = toml::from_str(std::str::from_utf8(&bytes)?)
                .map_err(|_| anyhow::anyhow!("TOML 格式有误"))?;
            let node = def
                .key
                .split('.')
                .try_fold(&doc, |v, k| v.get(k))
                .and_then(|n| n.as_table())
                .ok_or_else(|| anyhow::anyhow!("未找到 TOML 表"))?;
            node.keys()
                .filter(|k| valid_item(k))
                .take(MAX_ROWS)
                .cloned()
                .collect()
        }
        _ => bail!("无效数据源"),
    };
    budget(cancel, start)?;
    keys.sort();
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.push_front((def.clone(), hash, keys.clone()));
        cache.truncate(16);
    });
    Ok(keys)
}
fn collect_inner(
    def: &Definition,
    query: &ProjectQuery,
    cancel: &AtomicBool,
    started: Instant,
) -> Result<ProviderResult> {
    budget(cancel, started)?;
    def.validate()?;
    let root = local(&query.cwd)?;
    if def.kind == Kind::Builtin {
        // Explicit dispatch only. A spec may not pass arguments, environment overrides or executable names.
        let mut q = ProjectQuery::new(
            query.revision,
            def.builtin.split('.').next().unwrap(),
            Vec::<String>::new(),
            "",
            &root,
            Default::default(),
        );
        q.provider = Some(def.builtin.clone());
        return Ok(crate::providers::collect(&q, cancel));
    }
    let path = checked(&root, &def.path)?;
    let mut out = ProviderResult {
        project_root: Some(root.clone()),
        ..Default::default()
    };
    let mut push = |value: String, kind| {
        if valid_item(&value) {
            out.candidates.push(ProviderCandidate {
                value,
                kind,
                source: def.name.clone(),
                description: format!("本地项目 · {}", def.path),
            })
        }
    };
    if def.kind == Kind::Directory {
        out.watch_paths.push(path.clone());
        for entry in fs::read_dir(&path)?.take(512) {
            budget(cancel, started)?;
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            if linked(&meta)
                || (!meta.is_dir() && !meta.is_file())
                || (!def.extension.is_empty()
                    && !entry
                        .path()
                        .extension()
                        .is_some_and(|s| s == def.extension.as_str()))
            {
                continue;
            }
            push(
                format!("{}/{}", def.path, entry.file_name().to_string_lossy()),
                if meta.is_dir() {
                    CandidateKind::Directory
                } else {
                    CandidateKind::File
                },
            );
        }
        out.candidates.sort_by(|a, b| a.value.cmp(&b.value));
        out.candidates.truncate(MAX_ROWS);
    } else {
        out.watch_paths
            .push(path.parent().unwrap_or(&root).to_owned());
        for value in values(def, &path, cancel, started)? {
            push(value, CandidateKind::Value)
        }
    }
    budget(cancel, started)?;
    Ok(out)
}
pub(crate) fn collect(
    def: &Definition,
    query: &ProjectQuery,
    cancel: &AtomicBool,
) -> ProviderResult {
    collect_inner(def, query, cancel, Instant::now()).unwrap_or_else(|err| ProviderResult {
        incomplete: true,
        diagnostics: vec![format!("{}：{err}", def.name)],
        ..Default::default()
    })
}

pub fn read_spec(file: &Path) -> std::io::Result<String> {
    let meta = fs::symlink_metadata(file)?;
    if linked(&meta) || !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
        return Err(std::io::Error::other("规格必须是 2 MiB 以内的普通文件"));
    }
    let mut text = String::new();
    fs::File::open(file)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    if text.len() > 2 * 1024 * 1024 {
        return Err(std::io::Error::other("规格过大"));
    }
    Ok(text)
}
pub fn init(name: &str) -> Result<PathBuf> {
    use std::io::Write;
    ensure!(
        safe_path(name)
            && name.len() <= 48
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "请使用字母、数字、短横线或下划线"
    );
    let output = PathBuf::from(format!("{name}.toml"));
    let mut out = fs::File::create_new(&output)?;
    out.write_all(
        include_str!("../examples/specs/my-cli.toml")
            .replace("my-cli", name)
            .as_bytes(),
    )?;
    Ok(output)
}
pub(crate) fn exercise(catalog: &crate::spec_catalog::Catalog, case: &Case) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for (relative, content) in &case.files {
        let target = tmp.path().join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::write(&target, content)?;
    }
    let index = crate::engine::CommandIndex::default();
    let (base, mut request) = crate::completion::plan(
        &index,
        catalog,
        &case.line,
        case.line.len(),
        tmp.path(),
        None,
        1,
        Default::default(),
        false,
        true,
        &BTreeMap::new(),
    );
    // Only declared fixture providers run in a test. Never discover executables, read history or browse arbitrary paths.
    request.paths = false;
    request.project &= request.declaration.is_some();
    let updates = crate::sources::collect_once(&request);
    let project = &updates[0];
    ensure!(!project.incomplete, "{}", project.diagnostics.join("、"));
    for expected in &case.expect {
        ensure!(
            base.candidates
                .iter()
                .chain(&project.candidates)
                .any(|c| &c.label == expected),
            "缺少预期候选 {expected}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(kind: Kind, path: &str) -> Definition {
        Definition {
            name: "local.unit".into(),
            kind,
            path: path.into(),
            key: "scripts".into(),
            extension: String::new(),
            builtin: String::new(),
        }
    }
    #[test]
    fn projection_rechecks_content_and_respects_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("app.json");
        let q = ProjectQuery {
            cwd: tmp.path().into(),
            ..Default::default()
        };
        let source = sample(Kind::Json, "app.json");
        let flag = AtomicBool::new(false);
        for key in ["abc", "xyz"] {
            fs::write(&f, format!(r#"{{"scripts":{{"{key}":"not leaked"}}}}"#)).unwrap();
            let data = collect(&source, &q, &flag);
            assert_eq!(data.candidates[0].value, key);
            assert!(!format!("{data:?}").contains("not leaked"));
        }
        assert!(collect_inner(&source, &q, &flag, Instant::now() - TIME_LIMIT).is_err());
        assert!(collect(&source, &q, &AtomicBool::new(true)).incomplete);
        for text in [
            "{".into(),
            "a".repeat(BYTE_LIMIT as usize + 1),
            "{\"invalid\":{}}".into(),
        ] {
            fs::write(&f, text).unwrap();
            let bad = collect(&source, &q, &flag);
            assert!(bad.incomplete && bad.candidates.is_empty());
        }
        let keys = (0..500)
            .map(|i| (format!("id_{i}"), 1))
            .collect::<BTreeMap<_, _>>();
        fs::write(&f, serde_json::json!({"scripts":keys}).to_string()).unwrap();
        assert_eq!(collect(&source, &q, &flag).candidates.len(), 128);
    }
    #[test]
    fn paths_and_links_are_restricted() {
        for path in [
            "../outside",
            "/etc",
            "foo/../bad",
            "D:/a",
            "file:stream",
            "https://example.invalid/",
            "//unc/path",
            "a\\b",
            "x./bad",
            "NUL.txt",
            "a//b",
            "con",
            "\\\\?\\D:\\xyz",
        ] {
            assert!(!safe_path(path), "{path}")
        }
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(
            outside.path().join("outside.json"),
            r#"{"scripts":{"never":"unsafe"}}"#,
        )
        .unwrap();
        let link = tmp.path().join("bad");
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::symlink_dir;
            if symlink_dir(outside.path(), &link).is_err() {
                // A directory junction exercises reparse-point rejection without developer mode.
                let status=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command","New-Item -ItemType Junction -Path $env:BB_LINK -Target $env:BB_TARGET -ErrorAction Stop | Out-Null"]).env("BB_LINK",&link).env("BB_TARGET",outside.path()).status().unwrap();
                assert!(status.success());
            }
        }
        assert!(checked(tmp.path(), "bad/outside.json").is_err());
    }
}
