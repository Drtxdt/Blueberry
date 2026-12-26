//! Read-only completion data. Search command names in place and only inflate
//! the metadata pages used by the current worker.
mod format;
use format::{MAX_PAGE_BYTES, ROWS_PER_PAGE};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    cell::RefCell,
    collections::{HashSet, VecDeque},
    rc::Rc,
};

pub const VERSION: &str = "2.675.0";
struct Table(&'static [u8], &'static [u8]);
impl Table {
    fn len(&self) -> usize {
        self.1.len() / 4 - 1
    }

    fn at(&self, index: usize) -> Option<&'static [u8]> {
        let offset =
            |p: usize| u32::from_le_bytes(self.1[p * 4..p * 4 + 4].try_into().unwrap()) as usize;
        if index >= self.len() {
            return None;
        }
        self.0.get(offset(index)..offset(index + 1))
    }

    fn with_row<T>(&self, index: usize, read: impl FnOnce(&str) -> Option<T>) -> Option<T> {
        let page = self.at(index / ROWS_PER_PAGE)?;
        PAGES.with_borrow_mut(|pages| {
            // The packed slices point into immutable program data. Checking
            // identity avoids hashing the page contents on each option lookup.
            let entry = if let Some(i) = pages.iter().position(|(p, _)| std::ptr::eq(*p, page)) {
                pages.remove(i)?
            } else {
                let bytes =
                    miniz_oxide::inflate::decompress_to_vec_with_limit(page, MAX_PAGE_BYTES)
                        .ok()?;
                let text = String::from_utf8(bytes).ok()?;
                if pages.len() == CACHE_PAGES {
                    pages.pop_back();
                }
                (page, text)
            };
            pages.push_front(entry);
            read(pages.front()?.1.lines().nth(index % ROWS_PER_PAGE)?)
        })
    }

    fn decode<T: DeserializeOwned>(&self, index: usize) -> Option<T> {
        self.with_row(index, |row| serde_json::from_str(row).ok())
    }
}

// The page cache is separate from the existing cache of parsed nodes. It is
// bounded even when the caller enumerates every command for a catalog export.
const CACHE_PAGES: usize = 8;
type Pages = VecDeque<(&'static [u8], String)>;
thread_local! {static PAGES: RefCell<Pages> = const { RefCell::new(VecDeque::new()) };}
macro_rules! table {
    ($file:literal) => {
        Table(
            include_bytes!(concat!(env!("OUT_DIR"), "/", $file)),
            include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".idx")),
        )
    };
}
const KEYS: Table = table!("keys");
const COMMANDS: Table = table!("commands.tsv");
const OPTIONS: Table = table!("options.jsonl");

fn context_index(path: &str) -> Option<usize> {
    let (mut lo, mut hi) = (0, KEYS.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match KEYS.at(mid)?.cmp(path.as_bytes()) {
            std::cmp::Ordering::Equal => return Some(mid),
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Less => lo = mid + 1,
        }
    }
    None
}
const ROOTS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/roots.rs"));
pub fn roots() -> impl Iterator<Item = &'static str> {
    ROOTS.iter().map(|(name, _)| *name)
}
pub fn root_description(name: &str) -> Option<&'static str> {
    ROOTS
        .binary_search_by_key(&name, |r| r.0)
        .ok()
        .map(|i| ROOTS[i].1)
        .filter(|s| !s.is_empty())
}
pub fn context_count() -> usize {
    KEYS.len()
}
pub fn contains(name: &str) -> bool {
    context_index(name).is_some()
}
#[derive(Default, Deserialize, Debug)]
#[serde(default)]
struct Row {
    desc: String,
    children: Vec<(Vec<String>, String)>,
    options: Vec<usize>,
    args: Vec<Arg>,
    supplement: bool,
}
#[derive(Default, Deserialize, Debug)]
#[serde(default)]
struct Arg {
    kind: String,
    name: String,
    optional: bool,
    variadic: bool,
    values: Vec<(String, String)>,
}
#[derive(Default, Deserialize, Debug)]
#[serde(default)]
struct Flag {
    names: Vec<String>,
    desc: String,
    args: Vec<Arg>,
    repeat: bool,
    persistent: bool,
    requires: Vec<String>,
    conflicts: Vec<String>,
    separator: String,
}
#[derive(Debug)]
struct Node {
    row: Row,
    flags: Vec<Flag>,
}
impl Node {
    fn parse(path: &str) -> Option<Self> {
        let row: Row = COMMANDS.decode(context_index(path)?)?;
        let flags = row
            .options
            .iter()
            .map(|i| OPTIONS.decode(*i))
            .collect::<Option<Vec<_>>>()?;
        Some(Node { row, flags })
    }
}
type Cache = VecDeque<(String, Rc<Node>)>;
thread_local! {static RECENT:RefCell<Cache>=const {RefCell::new(VecDeque::new())};}
fn load(path: &str) -> Option<Rc<Node>> {
    RECENT.with_borrow_mut(|cache| {
        if let Some(i) = cache.iter().position(|(k, _)| k == path) {
            let pair = cache.remove(i)?;
            let n = Rc::clone(&pair.1);
            cache.push_front(pair);
            return Some(n);
        }
        let node = Rc::new(Node::parse(path)?);
        if cache.len() >= 24 {
            cache.pop_back();
        }
        cache.push_front((path.into(), Rc::clone(&node)));
        Some(node)
    })
}
pub fn description(path: &str) -> Option<String> {
    let node = load(path)?;
    (!node.row.desc.is_empty()).then(|| node.row.desc.clone())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Flag,
    Command,
    Value,
}
#[derive(Debug)]
pub struct Suggestion {
    pub label: String,
    pub description: String,
    pub kind: Kind,
    pub space: bool,
}
#[derive(Debug, Default)]
pub struct ResultSet {
    pub path: String,
    pub items: Vec<Suggestion>,
    pub hint: String,
    pub paths: bool,
    pub directories: bool,
    pub ended: bool,
    pub supplement: bool,
}
impl ResultSet {
    fn argument(&mut self, a: &Arg, prefix: &str) {
        self.paths = matches!(a.kind.as_str(), "dir" | "path");
        self.directories = a.kind == "dir";
        if !a.name.is_empty() {
            self.hint = format!(
                "{} <{}>{}",
                self.path,
                a.name,
                if a.variadic { "…" } else { "" }
            );
        }
        for (value, desc) in &a.values {
            self.items.push(Suggestion {
                label: format!("{prefix}{value}"),
                description: desc.clone(),
                kind: Kind::Value,
                space: true,
            });
        }
    }
}
/// Child lookup is exact: free positional input must not turn into a command path.
pub fn lookup(root: &str, args: &[String], prefix: &str) -> Option<ResultSet> {
    let mut path = root.to_owned();
    let mut stack = vec![load(&path)?];
    let mut seen = HashSet::new();
    let mut ended = false;
    let mut positional = 0usize;
    let mut pending: &[Arg] = &[];
    for token in args {
        if let Some((a, tail)) = pending.split_first() {
            if (!a.optional && !a.variadic) || !token.starts_with('-') {
                if !a.variadic {
                    pending = tail;
                }
                continue;
            }
            pending = &[];
        }
        if !ended && token == "--" {
            ended = true;
            continue;
        }
        let current = stack.last()?;
        if !ended && token.starts_with('-') {
            let (key, attached) = token
                .split_once('=')
                .map_or((token.as_str(), false), |(k, _)| (k, true));
            if let Some(flag) = stack
                .iter()
                .rev()
                .enumerate()
                .flat_map(|(i, n)| n.flags.iter().filter(move |f| i == 0 || f.persistent))
                .find(|f| f.names.iter().any(|n| n == key))
            {
                seen.extend(flag.names.iter().cloned());
                if !attached && flag.args.first().is_some_and(|a| !a.optional) {
                    pending = &flag.args
                }
            }
            continue;
        }
        if !ended
            && positional == 0
            && let Some((names, _)) = current
                .row
                .children
                .iter()
                .find(|(names, _)| names.contains(token))
        {
            path.push(' ');
            path.push_str(names.first()?);
            pending = &[];
            stack.push(load(&path)?);
        } else {
            positional += 1
        }
    }
    let current = stack.last()?;
    let mut out = ResultSet {
        path,
        ended,
        supplement: current.row.supplement,
        ..Default::default()
    };
    if let Some(arg) = pending
        .first()
        .filter(|a| !a.variadic || !prefix.starts_with('-'))
    {
        out.argument(arg, "");
        return Some(out);
    }
    if !ended && prefix.starts_with('-') {
        for (i, n) in stack.iter().rev().enumerate() {
            for f in n.flags.iter().filter(|f| i == 0 || f.persistent) {
                if !f.repeat && f.names.iter().any(|k| seen.contains(k))
                    || f.conflicts.iter().any(|k| seen.contains(k))
                    || f.requires.iter().any(|k| !seen.contains(k))
                {
                    continue;
                }
                for label in &f.names {
                    if let Some((flag, _)) = prefix.split_once('=')
                        && flag == label
                        && let Some(arg) = f.args.first()
                    {
                        out.items.clear();
                        out.argument(arg, &format!("{label}="));
                        return Some(out);
                    }
                    let separator = if f.separator == "=" { "=" } else { "" };
                    out.items.push(Suggestion {
                        label: format!("{label}{separator}"),
                        description: f.desc.clone(),
                        kind: Kind::Flag,
                        space: separator.is_empty(),
                    })
                }
            }
        }
    } else {
        if !ended && positional == 0 {
            for (names, desc) in &current.row.children {
                for name in names {
                    out.items.push(Suggestion {
                        label: name.clone(),
                        description: desc.clone(),
                        kind: Kind::Command,
                        space: true,
                    })
                }
            }
        }
        if let Some(arg) = current
            .row
            .args
            .get(positional)
            .or_else(|| current.row.args.last().filter(|a| a.variadic))
        {
            out.argument(arg, "")
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexed_pages_preserve_all_rows_and_bound_the_cache() {
        PAGES.with_borrow_mut(|pages| pages.clear());
        assert!(contains("git"));
        assert!(!contains("git invalid command that does not exist"));
        PAGES.with_borrow(|pages| assert!(pages.is_empty()));
        for (file, table) in [("commands.tsv", COMMANDS), ("options.jsonl", OPTIONS)] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../specs/fig")
                .join(file);
            let reference = std::fs::read_to_string(path).unwrap();
            for (index, line) in reference.lines().enumerate() {
                let payload = if file == "commands.tsv" {
                    let (key, data) = line.split_once('\t').unwrap();
                    assert_eq!(KEYS.at(index), Some(key.as_bytes()));
                    assert_eq!(context_index(key), Some(index));
                    data
                } else {
                    line
                };
                table
                    .with_row(index, |raw| {
                        assert_eq!(raw, payload, "{file} row {index}");
                        Some(())
                    })
                    .unwrap();
            }
            assert!(
                table
                    .with_row(reference.lines().count(), |_| Some(()))
                    .is_none()
            );
            assert!(table.with_row(usize::MAX, |_| Some(())).is_none());
            PAGES.with_borrow(|pages| {
                assert_eq!(pages.len(), CACHE_PAGES);
                assert!(pages.iter().all(|(_, text)| text.len() <= MAX_PAGE_BYTES));
            });
        }
    }

    #[test]
    fn all_indexed_records_decode() {
        assert_eq!(roots().count(), 708);
        for i in 0..KEYS.len() {
            let key = std::str::from_utf8(KEYS.at(i).unwrap()).unwrap();
            let row = Node::parse(key).unwrap_or_else(|| panic!("invalid catalog row {key}"));
            if !key.contains(' ') {
                assert!(
                    !row.flags.is_empty()
                        || !row.row.children.is_empty()
                        || !row.row.args.is_empty(),
                    "{key}"
                );
                assert!(lookup(key, &[], "").is_some());
            }
        }
    }
    #[test]
    fn values_and_end_of_options() {
        let r = lookup("rg", &[], "--sort=").unwrap();
        assert!(r.items.iter().any(|i| i.label == "--sort=path"));
        assert!(lookup("rg", &["--".into()], "--").unwrap().ended);
        assert!(
            lookup("aws", &["s3".into()], "")
                .unwrap()
                .items
                .iter()
                .any(|i| i.label == "cp")
        );
    }
}
