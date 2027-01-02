//! In-memory directory snapshots; no file-system work is performed by the UI.
use crate::model::{Candidate, CandidateKind, InputContext};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, ReadDir},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime},
};

const SCAN_ENTRY_BUDGET: usize = 512;
const SCAN_TIME_BUDGET: Duration = Duration::from_millis(4);

#[derive(Default)]
pub struct PathCache {
    directories: HashMap<PathBuf, Directory>,
    clock: u64,
    final_only: bool,
}
struct Directory {
    modified: Option<SystemTime>,
    entries: Vec<(String, bool)>,
    used: u64,
    reader: Option<ReadDir>,
    had_error: bool,
}
#[derive(Default)]
pub struct PathResult {
    pub candidates: Vec<Candidate>,
    pub incomplete: bool,
    /// The requested location cannot be scanned. This is a final fallback
    /// message for the user, not an outstanding discovery batch.
    pub diagnostic: Option<String>,
    pub scan_pending: bool,
}

impl PathCache {
    /// Synchronous callers drain every slice before returning one result.
    pub(crate) fn final_only() -> Self {
        Self {
            final_only: true,
            ..Self::default()
        }
    }

    pub fn invalidate(&mut self) {
        self.directories.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete(
        &mut self,
        line: &str,
        _cursor: usize,
        context: &InputContext,
        cwd: &Path,
        environment: &BTreeMap<String, String>,
        directories_only: bool,
        cancel: &AtomicBool,
    ) -> PathResult {
        self.complete_with_mode(
            line,
            _cursor,
            context,
            cwd,
            environment,
            directories_only,
            cancel,
            crate::invocation::ArgumentMode::PowerShell,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_with_mode(
        &mut self,
        line: &str,
        _cursor: usize,
        context: &InputContext,
        cwd: &Path,
        environment: &BTreeMap<String, String>,
        directories_only: bool,
        cancel: &AtomicBool,
        mode: crate::invocation::ArgumentMode,
    ) -> PathResult {
        let mut result = PathResult::default();
        if context.suppressed {
            return result;
        }
        let decoded = (mode == crate::invocation::ArgumentMode::NativeLegacy)
            .then(|| decode_legacy_path(&context.prefix))
            .flatten();
        let original_prefix = decoded.as_deref().unwrap_or(&context.prefix);
        let (head, prefix) = if original_prefix.starts_with('-') {
            original_prefix
                .find('=')
                .map(|i| (&original_prefix[..i + 1], &original_prefix[i + 1..]))
                .unwrap_or(("", original_prefix))
        } else {
            ("", original_prefix)
        };
        let raw = line
            .get(context.replace_start..context.replace_end)
            .unwrap_or("");
        let raw_value = if head.is_empty() {
            raw
        } else {
            raw_value_part(raw)
        };
        let (quote, _) = quote_state(raw_value);
        if let Some((braced, fragment)) = environment_name_fragment(prefix) {
            // A single-quoted `$env:` token is literal text. Do not expose
            // environment names here and do not expand it as a path below.
            if quote == Some('\'') {
                return result;
            }
            for name in environment.keys().filter(|name| {
                starts_with_ascii_case(name, fragment) && crate::environment::safe_name(name)
            }) {
                let value = environment_name(name, braced);
                // Keep a non-braced display label prefix-compatible with the
                // user's `$env:...` input even when the legal insertion must
                // switch to `${env:...}` for a name containing parentheses.
                let label = if !braced && !simple_environment_name(name) {
                    format!("$env:{name}")
                } else {
                    value.clone()
                };
                let insert = format_environment_name(&value, raw_value);
                result.candidates.push(Candidate {
                    label,
                    insert_text: insert,
                    description: "环境变量名称".into(),
                    kind: CandidateKind::Value,
                    id: format!("environment:{name}"),
                    source: "当前 PowerShell 环境".into(),
                    ..Default::default()
                });
            }
            return result;
        }

        let single_quoted = quote == Some('\'');
        let unix = matches!(
            mode,
            crate::invocation::ArgumentMode::Posix | crate::invocation::ArgumentMode::Fish
        );
        let home = if unix && !single_quoted {
            let bare = raw_value.trim_start_matches('"');
            ["~/", "$HOME/", "${HOME}/"].into_iter().find(|start| {
                (prefix.starts_with(start) && bare.starts_with(start)
                    || *start == "~/" && prefix == "~" && bare == "~")
                    && (!start.starts_with('~') || quote.is_none())
                    && (mode != crate::invocation::ArgumentMode::Fish || !start.starts_with("${"))
            })
        } else {
            None
        };
        let expanded = if unix {
            home.and_then(|start| {
                let root = environment.get("HOME").filter(|v| !v.is_empty())?;
                Some(format!(
                    "{}/{}",
                    root.trim_end_matches('/'),
                    prefix.strip_prefix(start).unwrap_or("")
                ))
            })
        } else {
            (!single_quoted)
                .then(|| expand(prefix, environment))
                .flatten()
        };
        let scan_value = expanded.as_deref().unwrap_or(prefix);
        // PowerShell expands `~` for cmdlets and directory navigation. Native
        // commands on pwsh 7.4 do not consistently receive that expansion, so
        // keep the spelling for known PowerShell path commands and use the
        // absolute scan value for native commands.
        let display_value = if !unix
            && !single_quoted
            && expanded.is_some()
            && starts_with_tilde(prefix)
            && !preserves_tilde(context, directories_only)
        {
            scan_value
        } else {
            prefix
        };
        let (scan_parent, scan_needle) = split_parent(scan_value);
        let display_parent = if display_value == "~" {
            if cfg!(windows) { "~\\" } else { "~/" }
        } else {
            split_parent(display_value).0
        };
        let directory = if scan_parent.is_empty() {
            cwd.to_path_buf()
        } else if Path::new(scan_parent).is_absolute() {
            PathBuf::from(scan_parent)
        } else {
            cwd.join(scan_parent)
        };
        if remote(&directory) || remote(cwd) {
            result.diagnostic = Some("网络路径请使用手动原生补全".into());
            return result;
        }
        let stamp = fs::metadata(&directory)
            .ok()
            .and_then(|m| m.modified().ok());
        self.clock = self.clock.wrapping_add(1);
        let needs_scan = self
            .directories
            .get(&directory)
            .is_none_or(|cached| cached.modified != stamp);
        if needs_scan {
            let read = match fs::read_dir(&directory) {
                Ok(read) => read,
                Err(error) => {
                    result.diagnostic = Some(format!("无法读取目录：{}", error.kind()));
                    return result;
                }
            };
            if self.directories.len() >= 64
                && !self.directories.contains_key(&directory)
                && let Some(old) = self
                    .directories
                    .iter()
                    .min_by_key(|(_, value)| value.used)
                    .map(|(path, _)| path.clone())
            {
                self.directories.remove(&old);
            }
            self.directories.insert(
                directory.clone(),
                Directory {
                    modified: stamp,
                    entries: Vec::new(),
                    used: self.clock,
                    reader: Some(read),
                    had_error: false,
                },
            );
        }
        let Some(snapshot) = self.directories.get_mut(&directory) else {
            return result;
        };
        snapshot.used = self.clock;
        if snapshot.reader.is_some() {
            let started = Instant::now();
            let mut finished = false;
            for _ in 0..SCAN_ENTRY_BUDGET {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if started.elapsed() >= SCAN_TIME_BUDGET {
                    break;
                }
                let entry = match snapshot.reader.as_mut().and_then(Iterator::next) {
                    Some(Ok(entry)) => entry,
                    Some(Err(_)) => {
                        snapshot.had_error = true;
                        continue;
                    }
                    None => {
                        finished = true;
                        break;
                    }
                };
                let Ok(kind) = entry.file_type() else {
                    snapshot.had_error = true;
                    continue;
                };
                let is_dir = if kind.is_symlink() {
                    if !crate::engine::local_link(&entry.path()) {
                        continue;
                    }
                    let Ok(metadata) = fs::metadata(entry.path()) else {
                        snapshot.had_error = true;
                        continue;
                    };
                    if !metadata.is_file() && !metadata.is_dir() {
                        continue;
                    }
                    metadata.is_dir()
                } else if kind.is_file() || kind.is_dir() {
                    kind.is_dir()
                } else {
                    continue;
                };
                snapshot
                    .entries
                    .push((entry.file_name().to_string_lossy().into_owned(), is_dir));
            }
            if finished {
                snapshot.reader = None;
                snapshot
                    .entries
                    .sort_by_cached_key(|(name, is_dir)| (!*is_dir, name.to_lowercase()));
            }
        }
        result.scan_pending = snapshot.reader.is_some();
        result.incomplete = result.scan_pending || snapshot.had_error;
        // Keep the same budgets, cancellation and directory stamp checks.
        // Rebuilding every matching candidate after each slice is quadratic
        // when the caller discards all but the last set.
        if self.final_only && result.scan_pending {
            return result;
        }
        let entries = &snapshot.entries;
        let needle = scan_needle.to_lowercase();
        let separator = if matches!(
            mode,
            crate::invocation::ArgumentMode::Posix | crate::invocation::ArgumentMode::Fish
        ) || display_value.contains('/') && !display_value.contains('\\')
        {
            '/'
        } else if display_value.contains('\\') {
            '\\'
        } else {
            std::path::MAIN_SEPARATOR
        };
        // Only the copied parent can contain a user-supplied environment
        // expression. The matched name can have a different UTF-8 length
        // from the typed fragment (for example, "k" matching "K").
        let preserved_parent = if display_value == prefix {
            display_parent
        } else {
            ""
        };
        let preserves_expression = !single_quoted
            && preserved_parent.char_indices().any(|(index, ch)| {
                ch == '$'
                    && environment_expression_end(preserved_parent, index, preserved_parent.len())
                        .is_some()
            });
        for (name, is_dir) in entries {
            if cancel.load(Ordering::Relaxed) {
                result.incomplete = true;
                break;
            }
            if (directories_only && !is_dir) || !path_name_matches(name, &needle) {
                continue;
            }
            let insert = format!(
                "{display_parent}{name}{}",
                if *is_dir {
                    separator.to_string()
                } else {
                    String::new()
                }
            );
            let formatted = if unix {
                let start = home.unwrap_or("");
                let tail = insert.strip_prefix(start).unwrap_or(&insert);
                let quoted = match quote {
                    Some('"') => {
                        let mut value = String::from("\"");
                        value.push_str(start);
                        for ch in tail.chars() {
                            if matches!(ch, '"' | '$' | '\\' | '\x60') {
                                value.push('\\');
                            }
                            value.push(ch);
                        }
                        value.push('"');
                        value
                    }
                    Some('\'') if !tail.contains(['\'', '\\']) => format!("'{tail}'"),
                    _ => format!("{start}{}", crate::invocation::literal(tail, mode)),
                };
                format!(
                    "{}{quoted}",
                    if head.is_empty() {
                        String::new()
                    } else {
                        crate::invocation::literal(head, mode)
                    }
                )
            } else if mode == crate::invocation::ArgumentMode::NativeLegacy && !preserves_expression
            {
                crate::invocation::literal(&format!("{head}{insert}"), mode)
            } else {
                format_path_value(head, &insert, preserved_parent.len(), raw_value, *is_dir)
            };
            result.candidates.push(Candidate {
                label: name.clone(),
                insert_text: formatted,
                description: if *is_dir { "目录" } else { "文件" }.into(),
                kind: if *is_dir {
                    CandidateKind::Directory
                } else {
                    CandidateKind::File
                },
                id: format!("path:{}", directory.join(name).display()),
                source: "本地路径".into(),
                ..Default::default()
            });
        }
        result
    }
}

// Completion can reopen a directory emitted as one legacy Windows argv word.
// Double quotes cannot be part of a Windows filename; only undo the wrapper
// and doubled closing backslashes produced by the shared literal renderer.
fn decode_legacy_path(value: &str) -> Option<String> {
    let body = value.strip_prefix('"')?;
    let closing = body.find('"')?;
    let inner = &body[..closing];
    let suffix = &body[closing + 1..];
    if suffix.contains('"') {
        return None;
    }
    let tail = inner.len() - inner.trim_end_matches('\\').len();
    if tail % 2 != 0 {
        return None;
    }
    Some(format!(
        "{}{}{suffix}",
        &inner[..inner.len() - tail],
        "\\".repeat(tail / 2)
    ))
}

fn raw_value_part(raw: &str) -> &str {
    raw.find('=').map(|index| &raw[index + 1..]).unwrap_or(raw)
}

/// Finish the directory token on acceptance, leaving completion prefixes
/// unchanged. Return true when the editor should move one UTF-16 unit (or
/// one UTF-8 byte) back inside the ASCII closing quote.
pub(crate) fn close_directory_quote(
    kind: CandidateKind,
    insert: &mut String,
    suffix: &str,
) -> bool {
    if kind != CandidateKind::Directory {
        return false;
    }
    let body = if insert.starts_with('-') {
        raw_value_part(insert)
    } else {
        insert.as_str()
    };
    let (Some(quote), closed) = quote_state(body) else {
        return false;
    };
    let path = if closed {
        body.strip_suffix(quote).unwrap_or_default()
    } else {
        body
    };
    if !path.ends_with(['/', '\\']) {
        return false;
    }
    // Some native completions replace only up to the existing delimiter.
    // Leave that delimiter and all following arguments outside the edit.
    if suffix.starts_with(quote) {
        if closed {
            insert.pop();
        }
        return false;
    }
    if !closed {
        insert.push(quote);
    }
    true
}

/// Return the first quote on a token and whether that quote is closed. The
/// parser intentionally mirrors the small lexical rules used by the engine:
/// doubled single quotes and backtick-escaped characters do not close a token.
fn quote_state(raw: &str) -> (Option<char>, bool) {
    let Some(first) = raw.as_bytes().first().copied() else {
        return (None, false);
    };
    let quote = match first {
        b'\'' => '\'',
        b'"' => '"',
        _ => return (None, false),
    };
    let bytes = raw.as_bytes();
    let mut index = 1;
    while index < bytes.len() {
        if quote == '\'' {
            if bytes[index] == b'\'' {
                if index + 1 < bytes.len() && bytes[index + 1] == b'\'' {
                    index += 2;
                    continue;
                }
                return (Some(quote), true);
            }
        } else {
            if bytes[index] == b'`' {
                index += 1;
                if index < bytes.len() {
                    index += raw[index..].chars().next().map(char::len_utf8).unwrap_or(1);
                }
                continue;
            }
            if bytes[index] == b'"' {
                return (Some(quote), true);
            }
        }
        index += raw[index..].chars().next().map(char::len_utf8).unwrap_or(1);
    }
    (Some(quote), false)
}

fn path_name_matches(name: &str, lowercase_prefix: &str) -> bool {
    // Only inspect the bytes needed for an ASCII match. Unicode lowercase
    // can change length or depend on the suffix, so keep the whole name there.
    let head = &name.as_bytes()[..name.len().min(lowercase_prefix.len())];
    if head.is_ascii() {
        head.eq_ignore_ascii_case(lowercase_prefix.as_bytes())
    } else {
        name.to_lowercase().starts_with(lowercase_prefix)
    }
}

fn starts_with_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Return the end of a PowerShell environment expression at `start`, but only
/// when the expression is wholly inside `limit`. This lets the formatter keep
/// `$env:NAME` or `${env:NAME}` executable while escaping literal `$` signs in
/// the candidate's newly inserted filename.
fn environment_expression_end(text: &str, start: usize, limit: usize) -> Option<usize> {
    let limit = limit.min(text.len());
    if start >= limit {
        return None;
    }
    if starts_with_ascii_case(&text[start..limit], "${env:") {
        let close = text[start + 6..limit].find('}')?;
        let end = start + 6 + close + 1;
        return (end <= limit).then_some(end);
    }
    if starts_with_ascii_case(&text[start..limit], "$env:") {
        let mut end = start + 5;
        while end < limit {
            let character = text[end..].chars().next()?;
            if character == '/' || character == '\\' || character.is_whitespace() {
                break;
            }
            end += character.len_utf8();
        }
        return (end > start + 5).then_some(end);
    }
    None
}

fn environment_name_fragment(prefix: &str) -> Option<(bool, &str)> {
    if starts_with_ascii_case(prefix, "${env:") {
        let rest = &prefix[6..];
        if rest.contains(['/', '\\']) {
            return None;
        }
        return Some((true, rest.strip_suffix('}').unwrap_or(rest)));
    }
    if starts_with_ascii_case(prefix, "$env:") {
        let rest = &prefix[5..];
        if rest.contains(['/', '\\']) {
            return None;
        }
        return Some((false, rest));
    }
    None
}

pub(crate) fn simple_environment_name(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first == '_' || first.is_ascii_alphabetic())
        && characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

pub(crate) fn environment_name(name: &str, braced: bool) -> String {
    if braced || !simple_environment_name(name) {
        format!("${{env:{name}}}")
    } else {
        format!("$env:{name}")
    }
}

fn format_environment_name(value: &str, raw: &str) -> String {
    let (quote, closed) = quote_state(raw);
    if quote == Some('"') {
        let mut result = String::from("\"");
        result.push_str(&escape_double_preserving_env(value, value.len()));
        if closed {
            result.push('"');
        }
        result
    } else {
        value.to_owned()
    }
}

fn split_parent(value: &str) -> (&str, &str) {
    value
        .rfind(['/', '\\'])
        .map(|index| (&value[..index + 1], &value[index + 1..]))
        .unwrap_or(("", value))
}

fn starts_with_tilde(value: &str) -> bool {
    value == "~" || value.starts_with("~/") || value.starts_with("~\\")
}

fn preserves_tilde(context: &InputContext, directories_only: bool) -> bool {
    if directories_only {
        return true;
    }
    let command = context
        .command
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&context.command)
        .to_ascii_lowercase();
    matches!(
        command.as_str(),
        "cd" | "chdir"
            | "pushd"
            | "push-location"
            | "set-location"
            | "sl"
            | "get-childitem"
            | "gci"
            | "dir"
            | "ls"
            | "get-content"
            | "gc"
            | "cat"
            | "type"
            | "get-item"
            | "gi"
            | "copy-item"
            | "cp"
            | "copy"
            | "move-item"
            | "mi"
            | "mv"
            | "move"
            | "remove-item"
            | "ri"
            | "rm"
            | "del"
            | "erase"
            | "rd"
            | "mkdir"
            | "md"
            | "new-item"
            | "ni"
            | "rename-item"
            | "rni"
            | "ren"
            | "resolve-path"
            | "join-path"
            | "split-path"
            | "test-path"
            | "get-acl"
            | "set-acl"
            | "invoke-item"
            | "ii"
    )
}

fn escape_single(text: &str) -> String {
    text.replace('\'', "''")
}

fn escape_double_preserving_env(text: &str, preserve_prefix: usize) -> String {
    let limit = preserve_prefix.min(text.len());
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        if index < limit
            && let Some(end) = environment_expression_end(text, index, limit)
        {
            result.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let character = text[index..].chars().next().unwrap_or('\0');
        if matches!(character, '`' | '"' | '$') {
            result.push('`');
        }
        result.push(character);
        index += character.len_utf8();
    }
    result
}

fn needs_double_quote(text: &str, preserve_prefix: usize) -> bool {
    let limit = preserve_prefix.min(text.len());
    let mut index = 0;
    while index < text.len() {
        if index < limit
            && let Some(end) = environment_expression_end(text, index, limit)
        {
            index = end;
            continue;
        }
        let character = text[index..].chars().next().unwrap_or('\0');
        if character.is_whitespace()
            || matches!(
                character,
                ';' | '|'
                    | '&'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '\''
                    | '"'
                    | '`'
                    | '*'
                    | '?'
                    | '['
                    | ']'
                    | ','
                    | '$'
                    | '@'
            )
            || (index == 0 && character == '#')
        {
            return true;
        }
        index += character.len_utf8();
    }
    false
}

fn escape_unquoted(text: &str, preserve_prefix: usize) -> String {
    let limit = preserve_prefix.min(text.len());
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        if index < limit
            && let Some(end) = environment_expression_end(text, index, limit)
        {
            result.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let character = text[index..].chars().next().unwrap_or('\0');
        if matches!(character, '`' | '$') {
            result.push('`');
        }
        result.push(character);
        index += character.len_utf8();
    }
    result
}

fn format_path_value(
    head: &str,
    text: &str,
    preserve_env_prefix: usize,
    raw: &str,
    is_dir: bool,
) -> String {
    let (quote, closed) = quote_state(raw);
    let close = closed || !is_dir;
    let body = match quote {
        Some('\'') => {
            let mut value = String::from("'");
            value.push_str(&escape_single(text));
            if close {
                value.push('\'');
            }
            value
        }
        Some('"') => {
            let mut value = String::from("\"");
            value.push_str(&escape_double_preserving_env(text, preserve_env_prefix));
            if close {
                value.push('"');
            }
            value
        }
        Some(_) => escape_unquoted(text, preserve_env_prefix),
        None if needs_double_quote(text, preserve_env_prefix) => {
            let mut value = String::from("\"");
            value.push_str(&escape_double_preserving_env(text, preserve_env_prefix));
            if !is_dir {
                value.push('"');
            }
            value
        }
        None => escape_unquoted(text, preserve_env_prefix),
    };
    format!("{head}{body}")
}

fn expand(prefix: &str, environment: &BTreeMap<String, String>) -> Option<String> {
    if starts_with_tilde(prefix) {
        let home = environment
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("USERPROFILE"))
            .or_else(|| {
                environment
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case("HOME"))
            })?
            .1;
        return Some(format!(
            "{home}{}",
            if prefix == "~" {
                if cfg!(windows) { "\\" } else { "/" }
            } else {
                &prefix[1..]
            }
        ));
    }
    let (end, name) = if starts_with_ascii_case(prefix, "${env:") {
        let close = prefix[6..].find('}')?;
        (6 + close + 1, &prefix[6..6 + close])
    } else if starts_with_ascii_case(prefix, "$env:") {
        let suffix = &prefix[5..];
        let end = suffix
            .find(['/', '\\'])
            .map(|index| index + 5)
            .unwrap_or(prefix.len());
        (end, &prefix[5..end])
    } else {
        return None;
    };
    let value = environment
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))?
        .1;
    Some(format!("{value}{}", &prefix[end..]))
}
fn remote(path: &Path) -> bool {
    let text = path.to_string_lossy();
    (text.starts_with("\\\\") && !text.starts_with("\\\\?\\"))
        || text.starts_with("//")
        || text.to_ascii_lowercase().starts_with("\\\\?\\unc\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context_for(line: &str, prefix: &str, command: &str) -> InputContext {
        let mut start = line.find(prefix).unwrap();
        if start > 0 && matches!(line.as_bytes()[start - 1], b'\'' | b'"') {
            start -= 1;
        }
        InputContext {
            command: command.to_owned(),
            prefix: prefix.to_owned(),
            replace_start: start,
            replace_end: line.len(),
            ..Default::default()
        }
    }

    fn candidate<'a>(result: &'a PathResult, label: &str) -> &'a Candidate {
        result
            .candidates
            .iter()
            .find(|candidate| candidate.label == label)
            .unwrap_or_else(|| panic!("missing candidate {label}: {:?}", result.candidates))
    }

    #[test]
    fn path_and_environment_prefixes_keep_their_distinct_case_rules() {
        // Include a shrinking fold, an expanding fold and contextual final sigma.
        let names = ["", "Dir", "a资料", "Kit", "İzmir", "ΟΣ", "ΟΣΑ", "a🫐.txt"];
        let prefixes = [
            "", "dir", "DIR/", "A", "a资", "ki", "K", "i", "İ", "οσ", "ος", "a🫐",
        ];
        for name in names {
            for prefix in prefixes {
                let lower = prefix.to_lowercase();
                assert_eq!(
                    path_name_matches(name, &lower),
                    name.to_lowercase().starts_with(&lower),
                    "path {name:?} prefix {prefix:?}"
                );
                assert_eq!(
                    starts_with_ascii_case(name, prefix),
                    name.to_ascii_lowercase()
                        .starts_with(&prefix.to_ascii_lowercase()),
                    "environment {name:?} prefix {prefix:?}"
                );
            }
        }
    }

    #[cfg(feature = "allocation-diagnostics")]
    #[test]
    fn ascii_prefix_checks_do_not_allocate_per_entry() {
        let before = crate::allocation_diagnostics::snapshot();
        for name in ["README.md", "src", "Report 资料", "x", ""] {
            let name = std::hint::black_box(name);
            std::hint::black_box(path_name_matches(name, "re"));
            std::hint::black_box(starts_with_ascii_case(name, "RE"));
        }
        let delta = crate::allocation_diagnostics::snapshot().since(before);
        assert_eq!(delta.allocations, 0);
        assert_eq!(delta.reallocations, 0);
    }

    #[test]
    fn unicode_filename_matches_do_not_split_the_inserted_path() {
        // Inject a single snapshot so even file systems normalizing K to K
        // exercise the byte-length mismatch between the edit and the entry.
        let root = tempfile::tempdir().unwrap();
        let mut cache = PathCache::default();
        let name = "Kit $file.txt";
        cache.directories.insert(
            root.path().to_owned(),
            Directory {
                modified: fs::metadata(root.path()).unwrap().modified().ok(),
                entries: vec![(name.into(), false)],
                reader: None,
                used: 0,
                had_error: false,
            },
        );
        let env = BTreeMap::from([("ROOT".into(), root.path().to_string_lossy().into_owned())]);
        for parent in ["", "$env:ROOT/", "${env:ROOT}/"] {
            for typed in ["k", "ki", "Ki"] {
                let prefix = format!("{parent}{typed}");
                let line = format!("Get-ChildItem {prefix}");
                let result = cache.complete(
                    &line,
                    line.len(),
                    &context_for(&line, &prefix, "Get-ChildItem"),
                    root.path(),
                    &env,
                    false,
                    &AtomicBool::new(false),
                );
                assert_eq!(
                    candidate(&result, name).insert_text,
                    format!("\"{parent}Kit `$file.txt\"")
                );
            }
        }
    }

    #[test]
    fn directories_environment_and_invalidation() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("中文目录")).unwrap();
        fs::write(tmp.path().join("file.txt"), "").unwrap();
        let mut cache = PathCache::default();
        let cancel = AtomicBool::new(false);
        let context = InputContext::default();
        let result = cache.complete("", 0, &context, tmp.path(), &BTreeMap::new(), true, &cancel);
        assert_eq!(result.candidates.len(), 1);
        assert_eq!(result.candidates[0].label, "中文目录");
        let context = InputContext {
            prefix: "$env:PA".into(),
            replace_end: 7,
            ..Default::default()
        };
        let result = cache.complete(
            "$env:PA",
            7,
            &context,
            tmp.path(),
            &BTreeMap::from([("PATH".into(), "secret".into())]),
            false,
            &cancel,
        );
        assert_eq!(result.candidates[0].insert_text, "$env:PATH");
        assert!(!format!("{:?}", result.candidates).contains("secret"));
        cancel.store(true, Ordering::Relaxed);
        cache.invalidate();
        assert!(
            cache
                .complete(
                    "",
                    0,
                    &InputContext::default(),
                    tmp.path(),
                    &BTreeMap::new(),
                    false,
                    &cancel
                )
                .incomplete
        );
    }

    #[test]
    fn environment_paths_keep_expression_and_quote_spaces_with_double_quotes() {
        let root = tempfile::tempdir().unwrap();
        let child = root.path().join("child");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("space file.txt"), "").unwrap();
        fs::create_dir(root.path().join("child dir")).unwrap();
        let separator = std::path::MAIN_SEPARATOR;
        let environment = BTreeMap::from([(
            "ROOT".to_owned(),
            root.path().to_string_lossy().into_owned(),
        )]);
        let prefix = format!("$env:ROOT{separator}child{separator}spa");
        let line = format!("Get-ChildItem {prefix}");
        let context = context_for(&line, &prefix, "Get-ChildItem");
        let mut cache = PathCache::default();
        let result = cache.complete(
            &line,
            line.len(),
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let file = candidate(&result, "space file.txt");
        assert_eq!(
            file.insert_text,
            format!("\"$env:ROOT{separator}child{separator}space file.txt\"")
        );
        assert!(!file.insert_text.contains("`$env:"));

        let prefix = format!("$env:ROOT{separator}child");
        let line = format!("Get-ChildItem {prefix}");
        let context = context_for(&line, &prefix, "Get-ChildItem");
        let result = cache.complete(
            &line,
            line.len(),
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let directory = candidate(&result, "child dir");
        assert_eq!(
            directory.insert_text,
            format!("\"$env:ROOT{separator}child dir{separator}")
        );
        assert!(!directory.insert_text.ends_with('"'));
    }

    #[test]
    fn single_quoted_environment_path_is_literal_and_not_expanded() {
        let cwd = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("child")).unwrap();
        fs::write(root.path().join("child").join("space file.txt"), "").unwrap();
        let separator = std::path::MAIN_SEPARATOR;
        let environment = BTreeMap::from([(
            "ROOT".to_owned(),
            root.path().to_string_lossy().into_owned(),
        )]);
        let prefix = format!("$env:ROOT{separator}child{separator}spa");
        let line = format!("Get-ChildItem '{prefix}");
        let context = context_for(&line, &prefix, "Get-ChildItem");
        let result = PathCache::default().complete(
            &line,
            line.len(),
            &context,
            cwd.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        assert!(result.candidates.is_empty());
    }

    #[test]
    fn braced_environment_names_and_paths_are_valid_power_shell_text() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("hello.txt"), "").unwrap();
        let separator = std::path::MAIN_SEPARATOR;
        let environment = BTreeMap::from([(
            "ProgramFiles(x86)".to_owned(),
            root.path().to_string_lossy().into_owned(),
        )]);
        let prefix = format!("${{env:ProgramFiles(x86)}}{separator}hel");
        let line = format!("Get-ChildItem {prefix}");
        let context = context_for(&line, &prefix, "Get-ChildItem");
        let result = PathCache::default().complete(
            &line,
            line.len(),
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let file = candidate(&result, "hello.txt");
        assert_eq!(
            file.insert_text,
            format!("${{env:ProgramFiles(x86)}}{separator}hello.txt")
        );
        assert!(!file.insert_text.contains("`$"));

        let prefix = "$env:Program";
        let line = format!("Get-ChildItem {prefix}");
        let context = context_for(&line, prefix, "Get-ChildItem");
        let result = PathCache::default().complete(
            &line,
            line.len(),
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let variable = candidate(&result, "$env:ProgramFiles(x86)");
        assert_eq!(variable.insert_text, "${env:ProgramFiles(x86)}");
    }

    #[test]
    fn tilde_is_kept_for_power_shell_paths_but_expanded_for_native_commands() {
        let root = tempfile::tempdir().unwrap();
        // Always require quoting after expansion, regardless of the system temp path.
        let home = root.path().join("sample home");
        let directory = home.join("tilde-dir");
        fs::create_dir_all(&directory).unwrap();
        let environment = BTreeMap::from([(
            "USERPROFILE".to_owned(),
            home.to_string_lossy().into_owned(),
        )]);
        let separator = std::path::MAIN_SEPARATOR;
        let prefix = format!("~{separator}tilde");
        let line = format!("Get-ChildItem {prefix}");
        let context = context_for(&line, &prefix, "Get-ChildItem");
        let result = PathCache::default().complete(
            &line,
            line.len(),
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let powershell = candidate(&result, "tilde-dir");
        assert_eq!(
            powershell.insert_text,
            format!("~{separator}tilde-dir{separator}")
        );

        let prefix = "~";
        let line = format!("Get-ChildItem {prefix}");
        let context = context_for(&line, prefix, "Get-ChildItem");
        let result = PathCache::default().complete(
            &line,
            line.len(),
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let powershell = candidate(&result, "tilde-dir");
        assert_eq!(
            powershell.insert_text,
            format!("~{separator}tilde-dir{separator}")
        );

        let line = format!("rg {prefix}");
        let context = context_for(&line, prefix, "rg");
        let result = PathCache::default().complete(
            &line,
            line.len(),
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let native = candidate(&result, "tilde-dir");
        let escaped = escape_double_preserving_env(&directory.to_string_lossy(), 0);
        assert_eq!(native.insert_text, format!("\"{escaped}{separator}"));
    }

    #[test]
    fn provider_keeps_a_directory_prefix_open_until_acceptance() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("中文😀 file.txt"), "").unwrap();
        fs::create_dir(root.path().join("中文😀 folder")).unwrap();
        for quote in ['\'', '"'] {
            let prefix = "中文😀";
            let line = format!("Get-ChildItem {quote}{prefix}");
            let context = context_for(&line, prefix, "Get-ChildItem");
            let result = PathCache::default().complete(
                &line,
                line.len(),
                &context,
                root.path(),
                &BTreeMap::new(),
                false,
                &AtomicBool::new(false),
            );
            let file = candidate(&result, "中文😀 file.txt");
            assert_eq!(file.insert_text, format!("{quote}中文😀 file.txt{quote}"));
        }
        let line = "Get-ChildItem \"中文😀";
        let context = context_for(line, "中文😀", "Get-ChildItem");
        let result = PathCache::default().complete(
            line,
            line.len(),
            &context,
            root.path(),
            &BTreeMap::new(),
            false,
            &AtomicBool::new(false),
        );
        let directory = candidate(&result, "中文😀 folder");
        assert_eq!(
            directory.insert_text,
            format!("\"中文😀 folder{}", std::path::MAIN_SEPARATOR)
        );
    }

    #[test]
    fn directory_acceptance_keeps_exactly_one_closer_and_an_interior_caret() {
        let dir = CandidateKind::Directory;
        for (prefix, expected) in [
            ("\".\\项目 文件\\", "\".\\项目 文件\\\""),
            ("\".\\项目 文件\\\"", "\".\\项目 文件\\\""),
            ("'it''s 😀/", "'it''s 😀/'"),
            ("--out=\"$env:HOME/a b/", "--out=\"$env:HOME/a b/\""),
        ] {
            let mut text = prefix.to_string();
            assert!(close_directory_quote(dir, &mut text, " --help"));
            assert_eq!(text, expected);
            let quote = expected.chars().last().unwrap();
            for with_closer in [prefix, expected] {
                let mut text = with_closer.to_string();
                assert!(!close_directory_quote(
                    dir,
                    &mut text,
                    &format!("{quote} --help")
                ));
                assert_eq!(text, expected.strip_suffix(quote).unwrap());
            }
        }
        for (kind, token) in [
            (dir, ".\\src\\"),
            (dir, "'\"legacy path\\\\\"'"),
            (CandidateKind::File, "'not a folder/'"),
            (CandidateKind::Option, "--out='dir/"),
        ] {
            let mut text = token.to_string();
            assert!(!close_directory_quote(kind, &mut text, ""));
            assert_eq!(text, token);
        }
    }

    #[test]
    fn environment_path_suffix_does_not_duplicate_existing_quote() {
        let root = tempfile::tempdir().unwrap();
        let child = root.path().join("child");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("space file.txt"), "").unwrap();
        let separator = std::path::MAIN_SEPARATOR;
        let environment = BTreeMap::from([(
            "ROOT".to_owned(),
            root.path().to_string_lossy().into_owned(),
        )]);
        let prefix = format!("$env:ROOT{separator}child{separator}spa");
        let line = format!("Get-ChildItem \"{prefix}XYZ\"");
        let cursor = line.find("spa").unwrap() + "spa".len();
        let context = context_for(&line, &prefix, "Get-ChildItem");
        let mut result = PathCache::default().complete(
            &line,
            cursor,
            &context,
            root.path(),
            &environment,
            false,
            &AtomicBool::new(false),
        );
        let mut file = candidate(&result, "space file.txt").clone();
        crate::completion::preserve_suffix(
            &mut file,
            &line,
            cursor,
            context.replace_start,
            context.replace_end,
        );
        assert_eq!(
            file.insert_text,
            format!("\"$env:ROOT{separator}child{separator}space file.txtXYZ\"")
        );
        result.candidates.clear();
    }
}
