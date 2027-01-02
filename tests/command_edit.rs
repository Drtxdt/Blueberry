use blueberry::{command::CommandModel, invocation::ArgumentMode, spec_catalog::Catalog};
fn model(line: &str, cursor: usize) -> CommandModel {
    CommandModel::parse(line, cursor, Catalog::builtin()).unwrap_or_else(|| panic!("{line}"))
}

#[test]
fn optional_filters_and_whole_environment_actions_do_not_prompt_for_a_package() {
    for line in [
        "conda list --name robot",
        "conda activate",
        "conda update -n robot -a",
        "conda remove --all --name robot",
        "python -m pip uninstall -r requirements.txt",
    ] {
        let m = model(line, line.len());
        assert!(
            m.fields.iter().all(|f| !f.missing),
            "{line}: {:?}",
            m.fields
        );
    }
    for line in [
        "conda remove --name robot",
        "python -m pip show",
        "pip uninstall -r",
    ] {
        assert!(
            model(line, line.len()).fields.iter().any(|f| f.missing),
            "{line}"
        );
    }
}

#[test]
fn delegated_modules_and_target_environments_keep_the_real_command_line() {
    use blueberry_cli::Shell;
    for shell in [
        Shell::Powershell,
        Shell::Pwsh,
        Shell::Bash,
        Shell::Zsh,
        Shell::Fish,
    ] {
        for (line, expected, source, old, new) in [
            (
                "python3 -u -m pip uninstall orchid --yes",
                "pip uninstall",
                "python.dependencies",
                "orchid",
                "cactus",
            ),
            (
                "conda list --name robot orchid",
                "conda list",
                "conda.environments",
                "robot",
                "demo",
            ),
            (
                "conda remove -n robot orchid --dry-run",
                "conda remove",
                "conda.packages",
                "orchid",
                "cactus",
            ),
            (
                "python -m pip show orchid",
                "pip show",
                "python.dependencies",
                "orchid",
                "cactus",
            ),
        ] {
            let original = format!("echo '中文' | {line} | echo done");
            let cursor = original.find(old).unwrap() + 1;
            let m = CommandModel::parse_for(&original, cursor, Catalog::builtin(), shell).unwrap();
            assert_eq!(m.context, expected, "{line}");
            let field = m
                .fields
                .iter()
                .position(|f| f.provider == source && f.value == old)
                .unwrap_or_else(|| panic!("{line}: {:?}", m.fields));
            let edited = m
                .preview(field, new, blueberry::command::literal_mode(shell))
                .unwrap();
            assert_eq!(edited, original.replacen(old, new, 1), "{shell:?}");
            assert_eq!(m.fields[field].value, old);
        }
    }
}

#[test]
fn eight_hundred_preserving_edits() {
    use blueberry_cli::Shell;
    for shell in [Shell::Pwsh, Shell::Bash, Shell::Zsh, Shell::Fish] {
        let mut n = 0;
        for (pattern, label, old, new) in [
            (
                "docker run -d -p # --name web nginx:latest",
                "主机端口",
                "8080:80",
                "3000:80",
            ),
            (
                "docker run -p 9000:90 -p # --rm demo",
                "容器端口",
                "8080:80",
                "8080:3000",
            ),
            (
                "git -C \"D:\\My Project\" switch -c #",
                "新分支名称",
                "feat",
                "3000",
            ),
            ("git switch # --track", "目标分支", "dev", "3000"),
            ("cargo test --release -p #", "工作区包", "core", "3000"),
            (
                "cargo test --features=# --test smoke",
                "特性名称",
                "all",
                "3000",
            ),
            ("npm run # -- --key=unknown", "项目脚本", "build", "3000"),
            ("pnpm run # -- --unknown", "项目脚本", "start", "3000"),
            (
                "docker compose -f compose.dev.yml up -d #",
                "服务",
                "api",
                "3000",
            ),
            (
                "Select-String -Pattern # -SimpleMatch",
                "-Pattern",
                "term",
                "3000",
            ),
        ] {
            for prefix in [
                "",
                "   ",
                "Write-Output '管道🫐' | ",
                "Get-Content \"中文 文件.txt\" | ",
            ] {
                for suffix in [
                    "",
                    "   ",
                    "  | Out-String",
                    " ; echo '另一个命令'",
                    " | Select-Object -First 2",
                ] {
                    let line = format!("{prefix}{}{suffix}", pattern.replace('#', old));
                    let m = CommandModel::parse_for(
                        &line,
                        line.len() - suffix.len(),
                        Catalog::builtin(),
                        shell,
                    )
                    .unwrap_or_else(|| panic!("{line}"));
                    let index = m
                        .fields
                        .iter()
                        .rposition(|f| f.label == label)
                        .unwrap_or_else(|| panic!("{line}: {:#?}", m.fields));
                    let output = m
                        .preview(index, "3000", blueberry::command::literal_mode(shell))
                        .unwrap();
                    assert_eq!(
                        output,
                        format!("{prefix}{}{suffix}", pattern.replace('#', new)),
                        "{line}"
                    );
                    n += 1;
                }
            }
        }
        assert_eq!(n, 200);
    }
}

#[test]
fn never_rewrite_an_expression_or_unrelated_argument() {
    for s in [
        "git switch $branch",
        "git switch \"feat/$name\"",
        "git switch 'unclosed",
        "git switch --unknown value",
        "git switch @args",
    ] {
        let m = model(s, s.len());
        assert!(!m.fields.iter().any(|f| f.editable), "{s}");
    }
    let line = "git log --one --graph";
    let m = model(line, 13);
    assert_eq!(
        m.preview(0, "--oneline", ArgumentMode::PowerShell).unwrap(),
        "git log --oneline --graph"
    );
    let line = "git -C \"D:\\My Project\" switch -c";
    let m = model(line, line.len());
    let idx = m.fields.iter().position(|f| f.missing).unwrap();
    assert_eq!(
        m.preview(idx, "feature/demo", ArgumentMode::PowerShell)
            .unwrap(),
        format!("{line} feature/demo")
    );
    assert!(
        m.preview(idx, "bad..ref", ArgumentMode::PowerShell)
            .is_err()
    );
    let line = "docker run --opaque=123 -p 127.0.0.1:8080:80/tcp --name 'web' nginx:latest";
    let m = model(line, line.len());
    let idx = m.fields.iter().position(|f| f.label == "主机端口").unwrap();
    assert_eq!(
        m.preview(idx, "3000", ArgumentMode::PowerShell).unwrap(),
        line.replace("8080", "3000")
    );
    assert!(m.preview(idx, "99999", ArgumentMode::PowerShell).is_err());
    let name = m.fields.iter().position(|f| f.label == "容器名称").unwrap();
    assert_eq!(
        m.preview(name, "web2", ArgumentMode::PowerShell).unwrap(),
        line.replace("'web'", "'web2'")
    );
}

#[test]
fn compose_file_and_switch_values() {
    use blueberry::providers::{ProjectQuery, collect};
    use std::sync::atomic::AtomicBool;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("compose.dev.yml"),
        "services:\n  web:\n    image: web\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("compose.yml"),
        "services:\n  prod:\n    image: prod\n",
    )
    .unwrap();
    let mut query = ProjectQuery::new(
        0,
        "docker",
        ["compose", "-f", "compose.dev.yml", "up", "-d"],
        "",
        dir.path(),
        Default::default(),
    );
    query.provider = Some("docker.compose.service".into());
    let result = collect(&query, &AtomicBool::new(false));
    assert_eq!(
        result
            .candidates
            .iter()
            .map(|v| v.value.as_str())
            .collect::<Vec<_>>(),
        ["web"]
    );
    let line = "docker run -d nginx";
    let m = model(line, line.len());
    for (name, value, result) in [
        ("后台运行", "关闭", "docker run  nginx"),
        ("退出后自动删除", "开启", "docker run -d --rm nginx"),
    ] {
        let idx = m.fields.iter().position(|f| f.label == name).unwrap();
        assert_eq!(
            m.preview(idx, value, ArgumentMode::PowerShell).unwrap(),
            result
        )
    }
}

#[test]
fn switch_before_a_missing_image_is_delimited() {
    let line = "docker run";
    let m = model(line, line.len());
    let i = m.fields.iter().position(|f| f.option == "-d").unwrap();
    assert_eq!(
        m.preview(i, "开启", ArgumentMode::PowerShell).unwrap(),
        "docker run -d"
    );
}

#[test]
fn unix_parser_observes_literal_boundaries_and_expansions() {
    use blueberry_cli::Shell;
    for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
        let parse = |s: &str| CommandModel::parse_for(s, s.len(), Catalog::builtin(), shell);
        let m = parse(r"echo '🫐' | env LANG=C sudo git -C My\ Repo switch -c topic").unwrap();
        assert_eq!(m.context, "git switch");
        assert_eq!(m.fields[0].value, "My Repo");
        assert!(
            m.preview(1, "new-topic", blueberry::command::literal_mode(shell))
                .unwrap()
                .ends_with("-c new-topic")
        );
        assert!(parse("git switch $(echo main)").is_none());
        assert!(
            parse("git switch $branch")
                .unwrap()
                .fields
                .iter()
                .all(|f| !f.editable)
        );
        assert!(parse("git switch main # ignore").is_none());
        let line = "cargo test -p util > output";
        let m = CommandModel::parse_for(line, line.find('>').unwrap(), Catalog::builtin(), shell)
            .unwrap();
        assert_eq!(
            m.preview(0, "demo name", blueberry::command::literal_mode(shell))
                .unwrap(),
            "cargo test -p 'demo name' > output"
        );
    }
}

#[test]
fn native_cli_inspection_and_fix_use_the_requested_dialect() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("test.toml"), "schema_version = 2\n").unwrap();
    for shell in ["bash", "zsh", "fish"] {
        let run = |args: &[&str]| {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_blueberry"))
                .current_dir(root.path())
                .args(["--config", "test.toml"])
                .args(args)
                .args(["--shell", shell, "--json"])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
        };
        let report = run(&[
            "inspect",
            "--line",
            "echo 'hi' | env LANG=C cargo test --release -p",
        ]);
        assert_eq!(report["context"], "cargo test");
        assert_eq!(report["diagnostics"][0]["code"], "missing_value");
        let rows = run(&[
            "fix",
            "--line",
            "git push",
            "--error",
            "has no upstream branch",
        ]);
        assert_eq!(rows[0]["command"], "git branch -vv");
        let capabilities = run(&["doctor"]);
        assert_eq!(capabilities["shell_capabilities"]["name"], shell);
    }
}
