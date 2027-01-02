//! Local term index for explicit palette queries. Nothing is built at shell startup.
use super::*;
use crate::ranking::UsageSnapshot;
use std::sync::LazyLock;

#[derive(Default)]
pub(crate) struct Context {
    tools: Vec<&'static str>,
    cwd: PathBuf,
    usage: Option<Arc<UsageSnapshot>>,
}

impl Context {
    pub(crate) fn new(cwd: &Path, usage: Option<Arc<UsageSnapshot>>) -> Self {
        let mut tools = vec![];
        if !cwd.to_string_lossy().starts_with("\\\\") {
            for dir in cwd.ancestors().take(5) {
                for (file, tool) in [
                    ("pnpm-lock.yaml", "pnpm"),
                    ("package.json", "npm"),
                    ("Cargo.toml", "cargo"),
                    ("uv.lock", "uv"),
                    ("pyproject.toml", "python"),
                    ("CMakeLists.txt", "cmake"),
                    ("compose.yaml", "docker"),
                    ("compose.yml", "docker"),
                    ("docker-compose.yml", "docker"),
                ] {
                    if !tools.contains(&tool) && dir.join(file).is_file() {
                        tools.push(tool)
                    }
                }
                if dir.join(".git").exists() {
                    tools.push("git");
                    break;
                }
            }
        }
        Self {
            tools,
            cwd: cwd.into(),
            usage,
        }
    }
    fn boost(&self, template: &CommandTemplate) -> f32 {
        let Some(tool) = template.tokens.first() else {
            return 0.0;
        };
        let local = if self.tools.contains(&tool.as_str()) {
            if tool == "pnpm" {
                15.
            } else if tool == "npm" && self.tools.contains(&"pnpm") {
                1.
            } else {
                10.
            }
        } else {
            0.
        };
        let used = self.usage.as_ref().map_or(0, |stats| {
            let key = template
                .tokens
                .iter()
                .take(2)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" ");
            stats.score_id(&key, &self.cwd).0.min(8)
        });
        local + used as f32
    }
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '的' | '请' | '帮' | '我' | '想' | '个' | '吗' | '？' | '?'
                )
        })
        .flat_map(char::to_lowercase)
        .collect()
}
pub(super) fn branch(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix('从')?;
    let (base, action) = rest
        .trim_start()
        .split_once([' ', '开', '建', '创', '新'])?;
    let action = compact(action);
    if !action.ends_with("分支")
        || base.is_empty()
        || !base
            .chars()
            .all(|c| c.is_alphanumeric() || "-._/".contains(c))
        || blueberry_guide::validate("guided:branch", "branch", base).is_err()
    {
        return None;
    }
    Some(base)
}
fn terms(text: &str) -> Vec<String> {
    let mut result = vec![];
    let mut last = None;
    let mut ascii = String::new();
    for c in text.chars().chain([' ']) {
        if c.is_ascii_alphanumeric() {
            ascii.push(c);
            last = None;
            continue;
        }
        if !ascii.is_empty() {
            result.push(std::mem::take(&mut ascii));
        }
        if !c.is_ascii() {
            if let Some(prev) = last {
                result.push(format!("{prev}{c}"))
            }
            last = Some(c)
        } else {
            last = None
        }
    }
    result
}
fn close(a: &str, b: &str) -> bool {
    if a.len() < 4 || !a.is_ascii() || !b.is_ascii() || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (a, b) = if a.len() > b.len() {
        (a.as_bytes(), b.as_bytes())
    } else {
        (b.as_bytes(), a.as_bytes())
    };
    let n = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    if n == b.len() {
        return true;
    }
    if a.len() > b.len() {
        return a[n + 1..] == b[n..];
    }
    a[n + 1..] == b[n + 1..]
        || (n + 1 < a.len() && a[n] == b[n + 1] && a[n + 1] == b[n] && a[n + 2..] == b[n + 2..])
}
struct Document {
    phrases: Vec<String>,
    freq: BTreeMap<String, u16>,
    length: f32,
    tool: String,
}
struct Index {
    entries: BTreeMap<String, Document>,
    df: BTreeMap<String, f32>,
    average: f32,
}
static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let mut entries = BTreeMap::new();
    let mut df = BTreeMap::<String, f32>::new();
    let mut total = 0.;
    for t in workflow_templates() {
        let mut phrases = t.tags.iter().map(|s| compact(s)).collect::<Vec<_>>();
        phrases.extend([
            compact(&t.name),
            compact(t.id.trim_start_matches("builtin:")),
            compact(
                &t.tokens
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
        ]);
        for line in include_str!("../../specs/intents.zh.txt").lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == t.id.strip_prefix("builtin:") {
                phrases.extend(parts.map(compact))
            }
        }
        phrases.sort();
        phrases.dedup();
        phrases.retain(|s| !s.is_empty());
        let mut freq = BTreeMap::new();
        let tool = t
            .tokens
            .first()
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        let mut length = 0.;
        for word in phrases.iter().flat_map(|p| terms(p)).chain(terms(&tool)) {
            *freq.entry(word).or_default() += 1;
            length += 1.;
        }
        for word in freq.keys() {
            *df.entry(word.clone()).or_default() += 1.;
        }
        total += length;
        entries.insert(
            t.id,
            Document {
                phrases,
                freq,
                length,
                tool,
            },
        );
    }
    let n = entries.len() as f32;
    for count in df.values_mut() {
        *count = (1. + (n - *count + 0.5) / (*count + 0.5)).ln()
    }
    Index {
        entries,
        df,
        average: total / n,
    }
});

pub(super) struct Search {
    query: String,
    words: Vec<String>,
    tokens: Vec<String>,
    base: Option<String>,
}
impl Search {
    pub fn new(text: &str) -> Self {
        let query = compact(text).replace("一下", "").replace("看看", "查看");
        let words = text
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let tokens = terms(&query);
        Self {
            query,
            words,
            tokens,
            base: branch(text).map(str::to_owned),
        }
    }
    pub fn rank(&self, item: &mut SavedCommand, project: &Context) -> Option<f32> {
        if self.query.is_empty() {
            return Some(0.);
        }
        // English names remain searchable in a Chinese session as well.
        let translated = if self.query.is_ascii() && item.kind == HubKind::Template {
            item.template
                .as_ref()
                .and_then(|t| presentation::translation(&t.id))
                .map_or("", |p| p.0)
        } else {
            ""
        };
        let all = format!(
            "{} {} {} {} {translated}",
            item.name,
            item.description,
            item.command,
            item.tags.join(" ")
        )
        .to_lowercase();
        let literal = self.words.iter().all(|w| all.contains(w));
        let fallback = if compact(&item.name) == self.query {
            Some(160.)
        } else {
            literal.then_some(64.)
        };
        let Some(t) = item.template.as_mut() else {
            return fallback;
        };
        let Some(doc) = INDEX.entries.get(&t.id) else {
            return fallback;
        };
        if let Some(base) = &self.base
            && t.id == "builtin:git-create"
        {
            if let Some(field) = t.parameters.iter_mut().find(|f| f.name == "base") {
                field.default = base.clone()
            }
            return Some(250.);
        }
        let mut score = fallback.unwrap_or(0.);
        let tool_query = self.query.strip_prefix(&doc.tool).filter(|s| !s.is_empty());
        for alias in &doc.phrases {
            let exact = if alias == &self.query {
                150.
            } else if tool_query == Some(alias) {
                180.
            } else if alias.contains(&self.query) {
                80.
            } else if close(alias, &self.query) {
                57.
            } else {
                0.
            };
            if exact > score {
                score = exact
            }
        }
        let mut matched = 0;
        let mut bm = 0.;
        for word in &self.tokens {
            if let Some(&tf) = doc.freq.get(word) {
                matched += 1;
                let tf = tf as f32;
                bm += INDEX.df[word] * tf * 2.2
                    / (tf + 1.2 * (0.25 + 0.75 * doc.length / INDEX.average));
            }
        }
        // A rare technical term may be the only useful word in a long
        // natural-language question. Common bigrams still need corroboration.
        if score == 0. && (matched == 0 || (matched * 2 < self.tokens.len() && bm < 2.4)) {
            return None;
        }
        Some(score + bm.min(18.) + project.boost(t))
    }
}

#[test]
fn top_three_by_tool_family() {
    let cases = include_str!("../../tests/intent_cases.txt");
    let mut settings = config::Config::default();
    settings.history.private = true;
    let mut families = BTreeMap::<&str, (usize, usize)>::new();
    let mut count = 0;
    for row in cases.lines() {
        let mut fields = row.split('|');
        let id = fields.next().unwrap();
        let family = match id.split('-').next().unwrap() {
            "pnpm" => "npm",
            "uv" => "python",
            name => name,
        };
        for q in fields {
            count += 1;
            let (rows, templates) = search_in(
                &settings,
                q,
                &[],
                None,
                None,
                &Context::default(),
                GuideView::new(blueberry_cli::Shell::Pwsh, false),
            );
            let metric = families.entry(family).or_default();
            metric.1 += 1;
            let top = rows
                .iter()
                .take(3)
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>();
            if top.iter().any(|s| s.ends_with(&format!("builtin:{id}"))) {
                metric.0 += 1;
            } else {
                println!("miss {id} {q} {top:?}");
            }
            if q.starts_with('从') {
                let form = &templates[&rows[0].id];
                assert_eq!(form.parameters[1].default, "main");
                assert_eq!(
                    form.render(&BTreeMap::from([("branch".into(), "topic".into())]))
                        .unwrap(),
                    "git switch -c topic main"
                );
            }
        }
    }
    println!("Top 3 {families:?}");
    assert_eq!(count, 300);
    for (family, (hits, n)) in families {
        assert!(hits * 100 >= 95 * n, "{family} {hits}/{n}")
    }
}
#[test]
fn package_manager_project_bias() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
    let ctx = Context::new(dir.path(), None);
    let rows = search_in(
        &Default::default(),
        "运行脚本",
        &[],
        None,
        None,
        &ctx,
        GuideView::new(blueberry_cli::Shell::Pwsh, false),
    )
    .0;
    assert!(
        rows[0].id.ends_with("pnpm-run"),
        "{:?}",
        rows.iter().map(|r| &r.id).collect::<Vec<_>>()
    );
    assert!(branch("从 bad;echo 开个新分支").is_none());
}
