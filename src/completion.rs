//! Shared planning and merging for the terminal host and diagnostic CLI.
use crate::{
    config::Config,
    engine::CommandIndex,
    model::{Candidate, CandidateKind, Completion, InputContext},
    ranking::{self, UsageSnapshot},
    sources::{SourceRequest, SourceUpdate},
    spec_catalog::Catalog,
};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::Arc,
};

#[allow(clippy::too_many_arguments)]
pub fn plan(
    index: &CommandIndex,
    catalog: &Catalog,
    line: &str,
    cursor: usize,
    cwd: &Path,
    context: Option<&InputContext>,
    revision: u64,
    environment: Arc<BTreeMap<String, String>>,
    fuzzy: bool,
    dynamic: bool,
    descriptions: &BTreeMap<String, String>,
) -> (Completion, SourceRequest) {
    plan_for(
        index,
        catalog,
        line,
        cursor,
        cwd,
        context,
        revision,
        environment,
        fuzzy,
        dynamic,
        descriptions,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn plan_for(
    index: &CommandIndex,
    catalog: &Catalog,
    line: &str,
    cursor: usize,
    cwd: &Path,
    context: Option<&InputContext>,
    revision: u64,
    environment: Arc<BTreeMap<String, String>>,
    fuzzy: bool,
    dynamic: bool,
    descriptions: &BTreeMap<String, String>,
    posix: bool,
) -> (Completion, SourceRequest) {
    plan_for_shell(
        index,
        catalog,
        line,
        cursor,
        cwd,
        context,
        revision,
        environment,
        fuzzy,
        dynamic,
        descriptions,
        if posix {
            blueberry_cli::Shell::Bash
        } else {
            blueberry_cli::Shell::Pwsh
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub fn plan_for_shell(
    index: &CommandIndex,
    catalog: &Catalog,
    line: &str,
    cursor: usize,
    cwd: &Path,
    context: Option<&InputContext>,
    revision: u64,
    environment: Arc<BTreeMap<String, String>>,
    fuzzy: bool,
    dynamic: bool,
    descriptions: &BTreeMap<String, String>,
    shell: blueberry_cli::Shell,
) -> (Completion, SourceRequest) {
    plan_window(
        index,
        catalog,
        line,
        cursor,
        cwd,
        context,
        revision,
        environment,
        fuzzy,
        dynamic,
        descriptions,
        shell,
        MenuWindow::default(),
    )
}

#[derive(Default)]
pub(crate) struct MenuWindow<'a> {
    pub usage: Option<&'a UsageSnapshot>,
    pub limit: Option<usize>,
    pub environment_history: &'a [String],
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_window(
    index: &CommandIndex,
    catalog: &Catalog,
    line: &str,
    cursor: usize,
    cwd: &Path,
    context: Option<&InputContext>,
    revision: u64,
    environment: Arc<BTreeMap<String, String>>,
    fuzzy: bool,
    dynamic: bool,
    descriptions: &BTreeMap<String, String>,
    shell: blueberry_cli::Shell,
    window: MenuWindow<'_>,
) -> (Completion, SourceRequest) {
    let posix = !shell.powershell() && shell != blueberry_cli::Shell::Cmd;
    let mut context = blueberry_parser::nested(
        context
            .cloned()
            .unwrap_or_else(|| index.input_context(line, cursor)),
    );
    let variables = if posix {
        crate::environment::posix(line, cursor, &context, &environment)
    } else {
        crate::environment::complete(
            line,
            cursor,
            &mut context,
            &environment,
            window.environment_history,
        )
    };
    if let Some(result) = variables {
        return (
            result,
            SourceRequest {
                revision,
                line: line.into(),
                cursor,
                context,
                cwd: cwd.into(),
                environment,
                argument_mode: crate::invocation::ArgumentMode::PowerShell,
                paths: false,
                directories_only: false,
                project: false,
                declaration: None,
                provider: None,
                fuzzy: false,
            },
        );
    }
    let spec = if posix
        && !context.suppressed
        && !context.command_position
        && catalog.shell_root(&context.command, true) != catalog.canonical_command(&context.command)
    {
        catalog.complete_root(context.command.clone(), &context.arguments, &context.prefix)
    } else if posix
        && !context.suppressed
        && !context.command_position
        && catalog
            .canonical_command(&context.command)
            .is_some_and(|target| {
                target != context.command && !matches!(target.as_str(), "python" | "pip" | "conda")
            })
        && blueberry_catalog::contains(&context.command)
    {
        crate::spec_catalog::imported(&context.command, &context.arguments, &context.prefix)
    } else {
        index.resolve_spec(&context, catalog, true, shell)
    };
    let provider = spec.as_ref().and_then(|s| s.provider.clone());
    let folded_prefix = context.prefix.to_ascii_lowercase();
    let expression = folded_prefix.starts_with("$env:") || folded_prefix.starts_with("${env:");
    let explicit_path = (context.prefix.contains(['/', '\\']) || context.prefix.starts_with('~'))
        && (context.command_position
            || (posix
                && ["./", "../", "/", "~/"]
                    .iter()
                    .any(|p| context.prefix.starts_with(p)))
            || spec
                .as_ref()
                .is_none_or(|s| s.path_values || s.options_ended));
    let paths = (!posix || context.command != "grep" || grep_path_slot(&context.arguments))
        && !context.suppressed
        && (expression
            || explicit_path
            || (!context.command_position
                && (context.command == "__shell_redirection"
                    || spec
                        .as_ref()
                        .is_none_or(|s| s.path_values || s.options_ended))))
        && (!context.prefix.starts_with('-') || spec.as_ref().is_some_and(|s| s.path_values));
    let directories_only = spec.as_ref().is_some_and(|s| s.directories_only)
        || matches!(
            context.command.to_ascii_lowercase().as_str(),
            "cd" | "set-location" | "push-location" | "pushd" | "chdir" | "sl"
        );
    let project = dynamic
        && !context.suppressed
        && !context.command_position
        && provider
            .as_ref()
            .is_some_and(|p| !p.starts_with("powershell."));
    let argument_mode = if posix {
        crate::invocation::ArgumentMode::Posix
    } else {
        index.argument_mode(&context.command, &environment, cwd)
    };
    let mut result = index.complete_resolved(
        line,
        cursor,
        cwd,
        if context.command_position && !paths {
            window
                .limit
                .filter(|&n| n <= crate::engine::MAX_RESULTS)
                .unwrap_or(usize::MAX)
        } else {
            usize::MAX
        },
        descriptions,
        &context,
        fuzzy,
        false,
        Some(catalog),
        spec,
        window.usage,
    );
    if posix {
        for c in &mut result.candidates {
            c.insert_text = blueberry_parser::posix::quote(&c.label);
        }
    }
    (
        result,
        SourceRequest {
            revision,
            line: line.into(),
            cursor,
            context,
            cwd: cwd.into(),
            environment,
            argument_mode,
            paths,
            directories_only,
            project,
            declaration: provider
                .as_ref()
                .and_then(|id| catalog.sources.get(id).cloned()),
            provider,
            fuzzy,
        },
    )
}

// A pattern can look like a path. Account for --, option arguments and
// bundled short options before touching the directory at the cursor.
fn grep_path_slot(args: &[String]) -> bool {
    let mut pattern = false;
    let mut options = true;
    let mut pending = None;
    for arg in args {
        if pending.take().is_some() {
            continue;
        }
        if options && arg == "--" {
            options = false;
        } else if options && arg.starts_with("--") {
            let (key, attached) = arg
                .split_once('=')
                .map_or((arg.as_str(), false), |(k, _)| (k, true));
            match key {
                "--regexp" | "--file" => {
                    pattern = true;
                    if !attached {
                        pending = Some(key == "--file");
                    }
                }
                "--after-context" | "--before-context" | "--context" | "--max-count"
                | "--exclude" | "--exclude-dir" | "--include" | "--devices" | "--directories"
                | "--label" | "--group-separator" | "--binary-files" | "--exclude-from"
                    if !attached =>
                {
                    pending = Some(key == "--exclude-from")
                }
                _ => {}
            }
        } else if options && arg.starts_with('-') && arg != "-" {
            let mut flags = arg[1..].chars();
            while let Some(c) = flags.next() {
                if "efABCmDd".contains(c) {
                    pattern |= matches!(c, 'e' | 'f');
                    if flags.as_str().is_empty() {
                        pending = Some(c == 'f');
                    }
                    break;
                }
            }
        } else {
            pattern = true;
        }
    }
    pending.unwrap_or(pattern)
}

pub fn merge(
    mut base: Completion,
    request: &SourceRequest,
    parts: [Option<&SourceUpdate>; 2],
    usage: Option<&UsageSnapshot>,
    limit: usize,
    descriptions: &BTreeMap<String, String>,
) -> Completion {
    for (index, part) in parts.into_iter().enumerate() {
        if let Some(part) = part {
            base.incomplete |= part.incomplete;
            base.pending |= part.scan_pending;
            base.error = base.error.or_else(|| part.menu_diagnostic.clone());
            base.candidates.extend(part.candidates.clone());
        } else {
            base.pending |= if index == 0 {
                request.project
            } else {
                request.paths
            };
            base.incomplete |= if index == 0 {
                request.project
            } else {
                request.paths
            };
        }
    }
    if base
        .candidates
        .first()
        .is_some_and(|c| c.source == "shell.env")
    {
        base.candidates.truncate(limit);
        return base;
    }
    let mut paths = Vec::new();
    for candidate in std::mem::take(&mut base.candidates) {
        if matches!(
            candidate.kind,
            CandidateKind::File | CandidateKind::Directory
        ) {
            paths.push(candidate);
        } else {
            base.candidates.push(candidate);
        }
    }
    ranking::sort(
        &mut base.candidates,
        &request.context.prefix,
        request.fuzzy,
        usage,
        &request.cwd,
        usize::MAX,
    );
    // Directory candidates already match the last path segment, rather than
    // the full expression used by command and option matching.
    paths.sort_by_cached_key(|c| (c.kind != CandidateKind::Directory, c.label.to_lowercase()));
    base.candidates.extend(paths);
    let mut seen = HashSet::new();
    base.candidates
        .retain(|c| seen.insert((c.insert_text.clone(), c.kind)));
    // Descriptions and suffix rendering do not affect ranking or identity.
    // Avoid formatting entries that can never be presented to the user.
    base.candidates.truncate(limit);
    for candidate in &mut base.candidates {
        if let Some(description) = descriptions.get(candidate.identity()) {
            candidate.description = description.clone();
            candidate.description_source = "user".into();
        }
        crate::knowledge::annotate(candidate);
        preserve_suffix(
            candidate,
            &request.line,
            request.cursor,
            base.replace_start,
            base.replace_end,
        );
    }
    base
}

/// A completion may grow the part left of the cursor, but must never discard
/// unrelated text on its right. Consume the longest matching suffix overlap.
pub fn preserve_suffix(
    candidate: &mut Candidate,
    line: &str,
    cursor: usize,
    start: usize,
    end: usize,
) {
    if start > cursor || cursor >= end {
        return;
    }
    let Some(mut suffix) = line.get(cursor..end) else {
        return;
    };
    if suffix.is_empty()
        || (candidate.id.starts_with("environment:")
            && candidate
                .insert_text
                .to_lowercase()
                .ends_with(&suffix.to_lowercase()))
    {
        return;
    }
    let quote = line
        .get(start..end)
        .and_then(|raw| raw.chars().next())
        .filter(|c| matches!(c, '\'' | '"'))
        .filter(|c| suffix.ends_with(*c) && candidate.insert_text.ends_with(*c));
    if let Some(quote) = quote {
        suffix = &suffix[..suffix.len() - quote.len_utf8()];
        candidate.insert_text.pop();
    }
    let mut overlap = 0;
    for (offset, _) in suffix
        .char_indices()
        .chain(std::iter::once((suffix.len(), '\0')))
    {
        if candidate.insert_text.ends_with(&suffix[..offset]) {
            overlap = offset;
        }
    }
    candidate.insert_text.push_str(&suffix[overlap..]);
    if let Some(quote) = quote {
        candidate.insert_text.push(quote);
    }
    candidate.append_space = false;
}

pub fn catalog_path(config: &Config, config_path: Option<&Path>) -> std::path::PathBuf {
    crate::config::specs_dir(config, config_path)
}

/// Keep an already published edit usable during a refresh of the exact same
/// request. A temporary empty provider frame is not a final empty result.
#[derive(Default)]
pub(crate) struct PublishedCompletion {
    previous: Option<(SourceRequest, Completion)>,
}

impl PublishedCompletion {
    pub(crate) fn clear(&mut self) {
        self.previous = None;
    }
    pub(crate) fn update(
        &mut self,
        request: &SourceRequest,
        mut current: Completion,
    ) -> Completion {
        if current.incomplete
            && current.candidates.is_empty()
            && let Some((old_request, old)) = self.previous.as_ref()
            && old_request == request
            && old.replace_start == current.replace_start
            && old.replace_end == current.replace_end
        {
            current.candidates.clone_from(&old.candidates);
        }
        self.previous = Some((request.clone(), current.clone()));
        current
    }
}

/// Shells with different escaping must agree for static and dynamic rows.
pub fn apply_dialect(
    shell: blueberry_cli::Shell,
    base: &mut Completion,
    request: &mut SourceRequest,
) {
    if shell == blueberry_cli::Shell::Fish {
        request.argument_mode = crate::invocation::ArgumentMode::Fish;
        for c in &mut base.candidates {
            if c.source == "shell.env" {
                if let Some(name) = c
                    .insert_text
                    .strip_prefix("${")
                    .and_then(|s| s.strip_suffix('}'))
                {
                    c.insert_text = format!("${name}");
                }
                continue;
            }
            c.insert_text = blueberry_parser::unix_line::fish_quote(&c.label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_path_renders_a_final_status_without_retaining_an_old_edit() {
        let root = tempfile::tempdir().unwrap();
        let subdir = root.path().join("folder");
        std::fs::create_dir(&subdir).unwrap();
        std::fs::create_dir(subdir.join("target")).unwrap();
        let line = "cd ./folder/t";
        let (base, mut request) = plan(
            &CommandIndex::default(),
            Catalog::builtin(),
            line,
            line.len(),
            root.path(),
            None,
            1,
            Arc::new(BTreeMap::new()),
            true,
            false,
            &BTreeMap::new(),
        );
        let collect = |req: &SourceRequest| {
            let [project, paths] = crate::sources::collect_once(req);
            merge(
                base.clone(),
                req,
                [Some(&project), Some(&paths)],
                None,
                20,
                &BTreeMap::new(),
            )
        };
        let mut published = PublishedCompletion::default();
        let first = published.update(&request, collect(&request));
        assert!(first.candidates.iter().any(|c| c.label == "target"));
        // A regular file in place of a directory fails even when run as admin.
        std::fs::remove_dir(subdir.join("target")).unwrap();
        std::fs::remove_dir(&subdir).unwrap();
        std::fs::write(&subdir, "").unwrap();
        for (cwd, expected) in [
            (root.path(), "无法读取目录"),
            (Path::new("//server/share"), "原生补全"),
        ] {
            request.cwd = cwd.to_owned();
            let result = published.update(&request, collect(&request));
            assert!(!result.pending);
            assert!(
                result.candidates.is_empty(),
                "a status must not offer an edit"
            );
            let frame = crate::menu::render_with_state(
                &result.candidates,
                0,
                line,
                80,
                &Config::default(),
                crate::menu::MenuState {
                    incomplete: result.pending,
                    diagnostic: result.error.as_deref(),
                    ..Default::default()
                },
                1,
            );
            assert!(
                frame.lines.iter().any(|row| row.contains(expected)),
                "{expected}: {frame:?}"
            );
        }
    }

    #[test]
    fn refresh_keeps_visible_candidate_but_final_empty_and_new_revision_do_not() {
        let index = CommandIndex::default();
        let (_, mut request) = plan(
            &index,
            Catalog::builtin(),
            "cd sa",
            5,
            Path::new("."),
            None,
            1,
            Arc::new(BTreeMap::new()),
            true,
            true,
            &BTreeMap::new(),
        );
        let complete = Completion {
            replace_start: 3,
            replace_end: 5,
            candidates: vec![Candidate {
                label: "sample".into(),
                insert_text: "sample".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let pending = Completion {
            replace_start: 3,
            replace_end: 5,
            incomplete: true,
            ..Default::default()
        };
        let mut published = PublishedCompletion::default();
        published.update(&request, complete.clone());
        let refreshed = published.update(&request, pending.clone());
        assert!(refreshed.incomplete);
        assert_eq!(refreshed.candidates, complete.candidates);
        let mut empty = pending.clone();
        empty.incomplete = false;
        assert!(published.update(&request, empty).candidates.is_empty());
        published.update(&request, complete.clone());
        request.revision += 1;
        assert!(
            published
                .update(&request, pending.clone())
                .candidates
                .is_empty()
        );
        published.update(&request, complete);
        published.clear();
        assert!(published.update(&request, pending).candidates.is_empty());
    }
    #[test]
    fn directory_parameters_filter_real_filesystem_results() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("sample-directory")).unwrap();
        std::fs::write(root.path().join("sample-file"), "fixture").unwrap();
        let index = CommandIndex::discover_with_env("".as_ref(), ".EXE".as_ref());
        for line in ["git -C sam", "npm --prefix sam", "pnpm --dir sam", "cd sam"] {
            let (base, request) = plan(
                &index,
                Catalog::builtin(),
                line,
                line.len(),
                root.path(),
                None,
                1,
                Arc::new(BTreeMap::new()),
                true,
                true,
                &BTreeMap::new(),
            );
            assert!(request.directories_only && request.paths, "{line}");
            let parts = crate::sources::collect_once(&request);
            let result = merge(
                base,
                &request,
                [Some(&parts[0]), Some(&parts[1])],
                None,
                100,
                &BTreeMap::new(),
            );
            assert!(
                result
                    .candidates
                    .iter()
                    .any(|c| c.label == "sample-directory"),
                "{line}"
            );
            assert!(
                result.candidates.iter().all(|c| c.label != "sample-file"),
                "{line}"
            );
        }
    }

    #[test]
    fn middle_insert_keeps_suffix_without_duplication() {
        for (line, cursor, value, expected) in [
            ("git", 1, "git", "git"),
            ("giXYZ", 2, "git", "gitXYZ"),
            ("'中文😀x'", 7, "'中文😀'", "'中文😀x'"),
            ("git tail", 2, "git", "git"),
        ] {
            let end = if line == "git tail" { 3 } else { line.len() };
            let mut c = Candidate {
                insert_text: value.into(),
                ..Default::default()
            };
            preserve_suffix(&mut c, line, cursor, 0, end);
            assert_eq!(c.insert_text, expected);
        }
    }

    #[test]
    fn manifest_values_flow_through_real_context_and_replacement_rules() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("Cargo.toml"),"[package]\nname='demo'\nversion='0.1.0'\n[features]\nfast=[]\njson=[]\n[[bin]]\nname='worker'\n").unwrap();
        std::fs::write(root.path().join("package.json"),r#"{"name":"demo-js","scripts":{"dev":"echo unused","test:unit":"echo unused"},"dependencies":{"local-dep":"1.0.0"}}"#).unwrap();
        let index =
            CommandIndex::discover_with_env(std::ffi::OsStr::new(""), std::ffi::OsStr::new(".EXE"));
        for (line, wanted) in [
            ("cargo build --features j", "json"),
            ("cargo build --features=fast,j", "'--features=fast,json'"),
            ("cargo build --bin w", "worker"),
            ("pnpm run te", "test:unit"),
        ] {
            let (base, request) = plan(
                &index,
                Catalog::builtin(),
                line,
                line.len(),
                root.path(),
                None,
                1,
                Arc::new(BTreeMap::new()),
                true,
                true,
                &BTreeMap::new(),
            );
            assert!(request.project, "missing provider for {line}");
            let parts = crate::sources::collect_once(&request);
            let merged = merge(
                base,
                &request,
                [Some(&parts[0]), Some(&parts[1])],
                None,
                100,
                &BTreeMap::new(),
            );
            assert!(
                merged.candidates.iter().any(|c| c.insert_text == wanted),
                "{line}: {:?}; {:?}",
                merged.candidates,
                parts[0].diagnostics
            );
            assert!(!merged.incomplete, "{line}");
        }
    }
}
