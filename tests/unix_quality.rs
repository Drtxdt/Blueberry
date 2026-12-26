use blueberry::{
    command::CommandModel, completion, engine::CommandIndex, sources, spec_catalog::Catalog,
};
use blueberry_cli::Shell;
use std::{collections::BTreeMap, path::Path, sync::Arc};

fn complete(line: &str, cursor: usize, sh: Shell, cwd: &Path) -> blueberry::model::Completion {
    let c = blueberry_parser::posix::context(line, cursor);
    let env = BTreeMap::from([("BLUE_TEST".to_owned(), "secret-NEVER".to_owned())]);
    let (mut b, mut req) = completion::plan_for(
        &CommandIndex::default(),
        Catalog::builtin(),
        line,
        cursor,
        cwd,
        Some(&c),
        1,
        Arc::new(env),
        true,
        false,
        &BTreeMap::new(),
        true,
    );
    completion::apply_dialect(sh, &mut b, &mut req);
    let u = sources::collect_once(&req);
    completion::merge(
        b,
        &req,
        [Some(&u[0]), Some(&u[1])],
        None,
        100,
        &BTreeMap::new(),
    )
}

#[test]
fn gnu_choices_replace_only_the_active_value_and_allow_multiple_patterns() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("notes.txt"), "").unwrap();
    for sh in [Shell::Bash, Shell::Zsh, Shell::Fish] {
        for (typed, expected) in [
            ("git diff-", "git diff-files"),
            ("git diff-i", "git diff-index"),
            ("git diff-t", "git diff-tree"),
            ("git clone --remote-s", "git clone --remote-submodules"),
            ("git config --gl", "git config --global"),
            ("git config --type=bo", "git config --type=bool"),
            ("git pull --dee", "git pull --deepen"),
            ("git diff --break-r", "git diff --break-rewrites"),
            ("git switch --tra", "git switch --track"),
            ("git rebase --ed", "git rebase --edit-todo"),
            ("git grep --function-c", "git grep --function-context"),
            ("git merge --fi", "git merge --file"),
            ("make --output-sync=tar", "make --output-sync=target"),
            ("make --kee", "make --keep-going"),
            ("gcc --sysr", "gcc --sysroot"),
            ("cat --show-t", "cat --show-tabs"),
            ("grep --dere", "grep --dereference-recursive"),
            ("sort --para", "sort --parallel"),
            ("xargs --sho", "xargs --show-limits"),
            ("ln --phy", "ln --physical"),
            ("head --sile", "head --silent"),
            ("date --univ", "date --universal"),
            ("git diff-files --name-o", "git diff-files --name-only"),
            ("git diff-index --ca", "git diff-index --cached"),
            ("git diff-tree --no-comm", "git diff-tree --no-commit-id"),
            ("ls --gro", "ls --group-directories-first"),
            ("ls --sort=ext", "ls --sort=extension"),
            ("ls --time-style=lon", "ls --time-style=long-iso"),
            ("ls --color=au", "ls --color=auto"),
            ("grep --color=ne", "grep --color=never"),
            (
                "grep --binary-files=wit",
                "grep --binary-files=without-match",
            ),
            ("grep --directories=rec", "grep --directories=recurse"),
            ("grep -e 错误 --reg", "grep -e 错误 --regexp"),
            (
                "grep --exclude '*.txt' --excl",
                "grep --exclude '*.txt' --exclude",
            ),
        ] {
            let suffix = " | wc -l";
            let line = format!("{typed}{suffix}");
            let r = complete(&line, typed.len(), sh, root.path());
            let edits = r
                .candidates
                .iter()
                .take(3)
                .map(|c| {
                    let mut edited = line.clone();
                    edited.replace_range(r.replace_start..r.replace_end, &c.insert_text);
                    edited
                })
                .collect::<Vec<_>>();
            assert!(
                edits.contains(&format!("{expected}{suffix}")),
                "{sh:?} {typed} {edits:?}"
            );
        }
        for line in [
            "ls --color ./no",
            "grep --color 错误 ./no",
            "grep --exclude-from ./no",
        ] {
            let result = complete(line, line.len(), sh, root.path());
            assert!(
                result.candidates.iter().any(|c| c.label == "notes.txt"),
                "{sh:?} {line}"
            );
        }
    }
}

#[test]
fn grep_only_scans_files_after_the_pattern_or_at_a_file_argument() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("notes.txt"), "").unwrap();
    for shell in [Shell::Zsh, Shell::Bash, Shell::Fish] {
        for (args, expected) in [
            ("-n", false),
            ("-e", false),
            ("--", false),
            ("-f", true),
            ("-n 错误", true),
            ("-ie 错误", true),
            ("-e错误", true),
            ("--regexp=错误", true),
            ("-C 2", false),
            ("-C 2 错误", true),
            ("--group-separator divider", false),
            ("--group-separator divider 错误", true),
            ("-- -n", true),
            ("-f patterns", true),
        ] {
            let line = format!("grep {args} ./no");
            let rows = complete(&line, line.len(), shell, root.path());
            assert_eq!(
                rows.candidates.iter().any(|c| c.label == "notes.txt"),
                expected,
                "{line}"
            );
        }
    }
}

#[test]
fn unix_quoted_paths_do_not_execute_expansions_and_keep_following_words() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("中文 $x")).unwrap();
    for sh in [Shell::Zsh, Shell::Bash, Shell::Fish] {
        for (left, right, expected) in [
            ("cd \"中", "\" remains", "cd \"中文 \\$x/\" remains"),
            ("cd '中", "' remains", "cd '中文 $x/' remains"),
        ] {
            let mut line = format!("{left}{right}");
            let result = complete(&line, left.len(), sh, root.path());
            let row = result.candidates.first().unwrap();
            line.replace_range(result.replace_start..result.replace_end, &row.insert_text);
            assert_eq!(line, expected);
        }
    }
}

#[test]
fn unix_names_do_not_expand_and_preserve_assignment_values() {
    for sh in [Shell::Bash, Shell::Zsh, Shell::Fish] {
        for (left, right, expected) in [
            ("echo $BLU", "", "echo $BLUE_TEST"),
            (
                "echo \"${HO",
                "}\"",
                if sh == Shell::Fish {
                    "echo \"$HOME\""
                } else {
                    "echo \"${HOME}\""
                },
            ),
            ("export HTTP_P", "=keep", "export HTTP_PROXY=keep"),
            ("export HTTP_P", "", "export HTTP_PROXY="),
        ] {
            let mut line = format!("{left}{right}");
            let r = complete(&line, left.len(), sh, Path::new("."));
            assert!(!format!("{r:?}").contains("secret-NEVER"));
            let c = r
                .candidates
                .first()
                .unwrap_or_else(|| panic!("{sh:?} {line}"));
            line.replace_range(r.replace_start..r.replace_end, &c.insert_text);
            assert_eq!(line, expected, "{sh:?}");
        }
        for text in ["echo '$BLU", r"echo \$BLU", "export HTTP_PROXY=secr"] {
            assert!(
                complete(text, text.len(), sh, Path::new("."))
                    .candidates
                    .iter()
                    .all(|c| c.source != "shell.env")
            );
        }
    }
}

#[test]
fn validate_every_unix_context_and_platform_alias_resolution() {
    let all = Catalog::builtin().list();
    assert!(all.iter().filter(|r| !r.path.contains(' ')).count() >= 200);
    assert!(all.len() >= 1500);
    let file: toml::Value = toml::from_str(include_str!("../specs/builtin/unix.toml")).unwrap();
    for node in file["nodes"].as_array().unwrap() {
        let path = node["path"].as_str().unwrap();
        let m = CommandModel::parse_for(path, path.len(), Catalog::builtin(), Shell::Bash)
            .unwrap_or_else(|| panic!("{path}"));
        assert_eq!(m.context, path);
        assert!(
            node["description"]
                .as_str()
                .unwrap()
                .chars()
                .any(|c| ('一'..='龥').contains(&c))
        );
    }
    assert_eq!(
        CommandModel::parse("ls", 2, Catalog::builtin())
            .unwrap()
            .command,
        "Get-ChildItem"
    );
}

#[test]
fn top_three_and_single_token_edits_by_family_and_shell() {
    let fixture = concat!(
        include_str!("fixtures/completion-quality.txt"),
        "\n",
        include_str!("fixtures/unix-quality.txt"),
        "\n",
        include_str!("fixtures/context-quality.txt"),
        "\n",
        include_str!("fixtures/modules-quality.txt")
    );
    let dir = tempfile::tempdir().unwrap();
    let mut count = 0;
    for sh in [Shell::Bash, Shell::Zsh, Shell::Fish] {
        let mut family = "";
        let mut scores = BTreeMap::<&str, (usize, usize, Vec<&str>)>::new();
        for row in fixture.lines().filter(|s| !s.is_empty()) {
            if row.starts_with('[') {
                family = row;
                continue;
            }
            if family == "[PowerShell]" {
                continue;
            }
            let (input, label) = row.split_once('|').unwrap();
            let prefix = &input[..=input.rfind(' ').unwrap()];
            let left = format!("echo '中文🫐' | {input}");
            let tail = " > 'log file'";
            let mut line = format!("{left}{}{tail}", label.chars().last().unwrap());
            let r = complete(&line, left.len(), sh, dir.path());
            let s = scores.entry(family).or_default();
            s.1 += 1;
            count += 1;
            let Some((index, c)) = r
                .candidates
                .iter()
                .enumerate()
                .find(|(_, c)| c.label == label)
            else {
                s.2.push(input);
                continue;
            };
            if index < 3 {
                s.0 += 1
            } else {
                s.2.push(input)
            }
            line.replace_range(r.replace_start..r.replace_end, &c.insert_text);
            assert_eq!(
                line,
                format!("echo '中文🫐' | {prefix}{label}{tail}"),
                "{sh:?}"
            );
        }
        eprintln!("{sh:?} {scores:?}");
        assert!(
            scores.values().all(|(hits, n, _)| *hits * 100 >= 95 * n),
            "{sh:?} {scores:?}"
        );
    }
    assert!(count >= 660);
}

#[test]
fn interpreter_dispatch_respects_arguments_and_option_groups() {
    let catalog = Catalog::builtin();
    let options = |command: &str, args: &str| {
        let args = args
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        catalog.complete_unfiltered(command, &args, "--").unwrap()
    };
    for args in [
        "script.py -m pip",
        "-c pass -m pytest",
        "-- -m pip",
        "-m unknown -m pip",
    ] {
        assert_eq!(options("python", args).context, "python", "{args}");
    }
    assert_eq!(
        options("python3", "-I -m pip install").context,
        "pip install"
    );
    let conda = options("conda", "install -n dev --channel community --offline");
    assert!(conda.candidates.iter().any(|c| c.name == "--channel"));
    for blocked in ["--name", "--prefix", "--offline"] {
        assert!(
            !conda.candidates.iter().any(|c| c.name == blocked),
            "{blocked}"
        );
    }
    let fresh = options("conda", "create -n");
    assert!(fresh.provider.is_none());
    let existing = options("conda", "env export -n");
    assert_eq!(existing.provider.as_deref(), Some("conda.environments"));
    assert!(
        !options("python", "-m venv --copies")
            .candidates
            .iter()
            .any(|c| c.name == "--symlinks")
    );
}

#[test]
fn python_modules_and_package_managers_preserve_the_pipeline() {
    let root = tempfile::tempdir().unwrap();
    for sh in [Shell::Bash, Shell::Zsh, Shell::Fish] {
        for (typed, insert) in [
            ("python3 -m http.s", "http.server"),
            ("python -X dev -m http.server --di", "--directory"),
            ("python3 -Wignore -m json.tool --no-en", "--no-ensure-ascii"),
            ("python -munittest discover --pat", "--pattern"),
            ("python3 -I -m unittest --qui", "--quiet"),
            ("python -m zipfile --extr", "--extract"),
            ("python -m pip show --iso", "--isolated"),
            ("pip3 freeze --requ", "--requirement"),
            ("pip download --cach", "--cache-dir"),
            ("pip3 uninstall --trus", "--trusted-host"),
            ("conda run --li", "--live-stream"),
            ("conda config --app", "--append"),
            ("conda env create --sol", "--solver"),
            ("conda list --full", "--full-name"),
            ("mamba update --force-r", "--force-reinstall"),
        ] {
            let line = format!("{typed} | cat");
            let out = complete(&line, typed.len(), sh, root.path());
            let labels: Vec<_> = out
                .candidates
                .iter()
                .take(3)
                .map(|c| c.label.as_str())
                .collect();
            assert!(labels.contains(&insert), "{sh:?} {typed} {labels:?}");
            let choice = out.candidates.iter().find(|c| c.label == insert).unwrap();
            let mut actual = line.clone();
            actual.replace_range(out.replace_start..out.replace_end, &choice.insert_text);
            assert_eq!(
                actual,
                format!("{} {insert} | cat", typed.rsplit_once(' ').unwrap().0)
            );
        }
    }
}

#[test]
fn pip_prefers_the_current_subcommand_before_global_options() {
    let root = tempfile::tempdir().unwrap();
    for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
        for (line, first) in [
            ("python -m pip install --req", "--requirement"),
            ("pip3 download --req", "--requirement"),
            ("pip wheel --req", "--requirement"),
            ("pip freeze --req", "--requirement"),
            ("pip uninstall --req", "--requirement"),
            ("pip install --up", "--upgrade"),
            ("pip install --require-v", "--require-virtualenv"),
            ("pip show --req", "--require-virtualenv"),
        ] {
            let out = complete(line, line.len(), shell, root.path());
            assert_eq!(
                out.candidates.first().map(|c| c.label.as_str()),
                Some(first),
                "{shell:?} {line}"
            );
        }
    }
}

#[test]
fn blocked_flag_explains_its_prerequisite_only_after_the_name_is_clear() {
    let cat = Catalog::builtin();
    let args = ["restore".into()];
    let ambiguous = cat.complete("git", &args, "--pathspec-f").unwrap();
    assert!(ambiguous.argument_hint.is_empty());
    let blocked = cat.complete("git", &args, "--pathspec-file").unwrap();
    assert!(blocked.candidates.is_empty());
    assert_eq!(
        blocked.argument_hint,
        "git restore --pathspec-from-file <PATH> --pathspec-file-nul"
    );
    let supplied = ["restore".into(), "--pathspec-from-file=paths.txt".into()];
    let ready = cat.complete("git", &supplied, "--pathspec-file").unwrap();
    assert_eq!(ready.candidates[0].name, "--pathspec-file-nul");
    assert!(ready.argument_hint.is_empty());
}

#[test]
fn module_options_are_scoped_and_aliases_share_one_identity() {
    let catalog = Catalog::builtin();
    let options = |name: &str, args: &str, prefix: &str| {
        let args: Vec<_> = args.split_whitespace().map(String::from).collect();
        catalog.complete(name, &args, prefix).unwrap()
    };
    let live = options("conda", "run", "--li");
    let canonical = options("conda", "run", "--no-ca");
    assert_eq!(live.candidates[0].key, canonical.candidates[0].key);
    assert_eq!(live.candidates[0].name, "--live-stream");
    assert!(live.candidates[0].detail.contains("--live-stream"));
    assert_eq!(
        options("conda", "run", "--")
            .candidates
            .iter()
            .filter(|c| c.key == live.candidates[0].key)
            .count(),
        1
    );
    for alias in ["-s", "--live-stream", "--no-capture-output"] {
        assert!(
            options("conda", &format!("run {alias}"), "--li")
                .candidates
                .is_empty()
        );
    }
    for (cmd, args, blocked) in [
        ("python", "-c code -m unittest", "--failfast"),
        ("python", "-W -m unittest", "--failfast"),
        ("python", "test.py -m http.server", "--directory"),
        ("python", "-m json.tool --compact", "--indent"),
        ("python", "-m pip list", "--target"),
        ("pip", "download --no-cache-dir", "--cache-dir"),
        ("pip3", "show -q", "--verbose"),
        ("conda", "create --only-deps", "--no-deps"),
        ("conda", "install --no-update-deps", "--update-deps"),
        ("conda", "env export --", "--ignore-channels"),
    ] {
        assert!(
            options(cmd, args, blocked).candidates.is_empty(),
            "{cmd} {args} {blocked}"
        );
    }
    let path = options("python", "-m http.server --directory", "");
    assert!(path.path_values && path.directories_only);
    assert!(options("pip", "download --cache-dir", "").directories_only);
    let mode = options("conda", "install", "--solver=li");
    assert_eq!(mode.candidates[0].name, "--solver=libmamba");
    let line = "python3 -X dev -m unittest discover --pattern '*.py'";
    for shell in [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Pwsh] {
        let parsed = CommandModel::parse_for(line, line.len(), catalog, shell).unwrap();
        assert_eq!(parsed.context, "python -m unittest discover");
        assert!(
            parsed
                .fields
                .iter()
                .any(|f| f.option == "--pattern" && f.editable)
        );
    }
}

#[test]
fn option_shaped_modes_are_consistent_in_the_editor_and_completion() {
    let catalog = Catalog::builtin();
    for mode in ["--install", "--build", "--workflow"] {
        let text = format!("cmake {mode}");
        for sh in [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Pwsh] {
            let model = CommandModel::parse_for(&text, text.len(), catalog, sh).unwrap();
            assert_eq!(model.context, text);
        }
        let found = catalog
            .complete_unfiltered("cmake", &[mode.into()], "")
            .unwrap();
        assert_eq!(found.context, text);
        let initial = catalog.complete_unfiltered("cmake", &[], "--").unwrap();
        assert_eq!(
            initial.candidates.iter().filter(|c| c.name == mode).count(),
            1
        );
        assert!(
            catalog
                .complete_unfiltered("cmake", &["--".into()], "--")
                .unwrap()
                .candidates
                .is_empty()
        );
    }
}
