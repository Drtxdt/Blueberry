use blueberry::{completion, config::Config, engine::CommandIndex, spec_catalog::Catalog};
use std::{collections::BTreeMap, env, fs, process::Command, sync::Arc};

fn cli(dir: &std::path::Path) -> Command {
    let mut proc = Command::new(env!("CARGO_BIN_EXE_blueberry"));
    proc.current_dir(dir)
        .arg("--config")
        .arg(dir.join("config.toml"))
        .env("BLUEBERRY_NO_HISTORY", "1")
        .env("APPDATA", dir)
        .env("LOCALAPPDATA", dir)
        .env("XDG_CONFIG_HOME", dir);
    proc
}
#[test]
fn localized_builtin_values_and_options_work_offline() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    for (line, expected) in [
        ("Test-Path -PathType ", "Container"),
        ("test-path -pathtype l", "Leaf"),
        ("Get-Content -encoding utf", "UTF8"),
        ("Get-Content -encoding:utf", "-encoding:UTF8"),
        ("Get-FileHash -Algorithm sha", "SHA256"),
        ("Select-String -Patt", "-Pattern"),
        ("node --ch", "--check"),
        ("node --inter", "--interactive"),
        ("python -m js", "json.tool"),
        ("pytest --col", "--collect-only"),
        ("ruff ch", "check"),
        ("ruff.exe check --sel", "--select"),
        ("rg --sm", "--smart-case"),
        ("code --reu", "--reuse-window"),
    ] {
        let out = cli(dir.path())
            .args(["complete", "--shell", "pwsh", "--line", line, "--json"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{line} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let matching: Vec<_> = result["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["label"] == expected)
            .collect();
        assert_eq!(matching.len(), 1, "{line} expected a single {expected}");
        assert_eq!(matching[0]["insert_text"], expected, "{line}");
        assert!(
            matching[0]["description"]
                .as_str()
                .unwrap()
                .chars()
                .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "{line} expected a Chinese description"
        );
    }
}

#[test]
fn cli_keeps_the_selected_powershell_edition_and_the_rest_of_the_pipeline() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.toml"),
        "[completion]\ndynamic = false\n",
    )
    .unwrap();
    let complete = |shell: &str, input: &str| {
        let line = format!("{input} | Out-String");
        let output = cli(dir.path())
            .env("BLUEBERRY_LANG", "en-US")
            .args(["complete", "--shell", shell, "--line", &line, "--cursor"])
            .arg(input.len().to_string())
            .arg("--json")
            .output()
            .unwrap();
        assert!(output.status.success(), "{shell} {line}");
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    for shell in ["pwsh", "powershell"] {
        let result = complete(shell, "Sort-Object -To");
        assert_eq!(
            result["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["label"] == "-Top"),
            shell == "pwsh",
            "{shell}"
        );
        let input = "Get-Item -ea:Si";
        let result = complete(shell, input);
        let candidate = result["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["label"] == "-ea:SilentlyContinue")
            .unwrap();
        assert!(candidate["description"].as_str().unwrap().contains("error"));
        let mut line = format!("{input} | Out-String");
        line.replace_range(
            result["replace_start"].as_u64().unwrap() as usize
                ..result["replace_end"].as_u64().unwrap() as usize,
            candidate["insert_text"].as_str().unwrap(),
        );
        assert_eq!(line, "Get-Item -ea:SilentlyContinue | Out-String");
    }
}

#[test]
fn offline_context_regressions() {
    let index = CommandIndex::default();
    let config = Config::default();
    let cwd = env::current_dir().unwrap();
    let catalog = Catalog::builtin();
    for (line, wanted) in [
        ("git log --one", "--oneline"),
        ("cargo test --feat", "--features"),
        ("git -C . log --one", "--oneline"),
        ("node --in", "--interactive"),
        ("npx --pa", "--package"),
        ("curl --hea", "--header"),
        ("rg --glo", "--glob"),
        ("code --inst", "--install-extension"),
        ("sudo git log --one", "--oneline"),
        ("aws s3 ", "cp"),
        ("gcloud compute ", "instances"),
        ("git status | rg --glo", "--glob"),
        ("git log --format=", "--format=oneline"),
        ("Get-ChildItem -Fi", "-Filter"),
        ("git statsu", "status"),
    ] {
        let (base, req) = completion::plan(
            &index,
            catalog,
            line,
            line.len(),
            &cwd,
            None,
            1,
            Arc::new(BTreeMap::new()),
            true,
            false,
            &config.descriptions,
        );
        let result = completion::merge(base, &req, [None, None], None, 100, &config.descriptions);
        assert!(
            result.candidates.iter().any(|c| c.label == wanted),
            "{line} expected {wanted}"
        );
        if line == "git statsu" {
            assert!(
                result
                    .candidates
                    .iter()
                    .any(|c| c.label == wanted && c.match_reason.contains("纠正"))
            );
        }
    }
}
#[test]
fn new_chinese_guides_accept_initials_and_quote_each_field() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    for (query, fields, preview) in [
        (
            "sswjnr",
            &["path=docs/我的 笔记.txt", "pattern=书签"][..],
            "Select-String -SimpleMatch -LiteralPath 'docs/我的 笔记.txt' -Pattern '书签'",
        ),
        (
            "搜索项目文本",
            &["pattern=todo list"],
            "rg -n -F -- 'todo list'",
        ),
        (
            "dkxmml",
            &["path=src demo"],
            "code --reuse-window 'src demo'",
        ),
        (
            "compose-exec",
            &["service=api"],
            "docker compose exec api sh",
        ),
    ] {
        let mut cmd = cli(dir.path());
        cmd.args(["guide", query, "--json"]);
        for field in fields {
            cmd.args(["--set", field]);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{query} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let items: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(items[0]["command"], preview, "{query}");
    }
}

#[test]
fn intents_aliases_and_preview_never_execute() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    for query in ["新建并切换分支", "xjbqhfz", "git-create"] {
        let out = cli(dir.path())
            .args([
                "guide",
                query,
                "--set",
                "branch=feature/test",
                "--set",
                "base=main",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{:?}",
            String::from_utf8_lossy(&out.stderr)
        );
        let items: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(items[0]["command"], "git switch -c feature/test main");
        assert!(items[0]["missing"].as_array().unwrap().is_empty());
    }
    for assignment in ["branch=--force", "branch=a..b", "branch=", "unknown=value"] {
        assert!(
            !cli(dir.path())
                .args(["guide", "git-create", "--set", assignment, "--json"])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let out = cli(dir.path())
        .args([
            "guide",
            "运行项目脚本",
            "--set",
            "script=build; echo side > created",
            "--json",
        ])
        .output()
        .unwrap();
    let items: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(items[0]["command"], "npm run 'build; echo side > created'");
    assert!(!dir.path().join("created").exists());
}
#[test]
fn shell_adapters_and_posix_offsets() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    for name in [
        "pwsh",
        "powershell",
        "bash",
        "zsh",
        "fish",
        "nu",
        "xonsh",
        "cmd",
    ] {
        let out = cli(dir.path())
            .args(["init", "--shell", name])
            .output()
            .unwrap();
        let script = String::from_utf8(out.stdout).unwrap();
        assert!(
            out.status.success() && script.contains("blueberry") && !script.contains("@ROOTS@"),
            "{name}"
        );
    }
    let line = "echo '中文' | env X=1 sudo git log --one";
    let out = cli(dir.path())
        .args(["complete", "--shell", "zsh", "--line", line, "--json"])
        .output()
        .unwrap();
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["replace_start"], line.len() - 5);
    assert_eq!(result["candidates"][0]["insert_text"], "--oneline");
    fs::write(dir.path().join("aa b'c"), "").unwrap();
    let out = cli(dir.path())
        .args([
            "complete", "--shell", "bash", "--line", "cat ./aa", "--words",
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "'./aa b'\\''c'"
    );
}
#[test]
fn migrate_preserves_original_and_install_is_no_clobber() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.toml");
    let original = "# preserve\r\n[ui]\r\nwidth = 91\r\n";
    fs::write(&cfg, original).unwrap();
    for flag in ["--check", "--apply", "--apply", "--rollback"] {
        let out = cli(dir.path()).args(["migrate", flag]).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let data = fs::read_to_string(&cfg).unwrap();
        if flag == "--apply" {
            assert!(data.contains("schema_version = 2") && data.contains("# preserve"))
        } else {
            assert_eq!(data, original)
        }
    }
    let file = dir.path().join("demo.toml");
    fs::write(
        &file,
        r#"schema_version=1
name="Demo"
version="1"
[[nodes]]
path="demo"
description="测试"
detail="测试命令"
examples=["demo"]
"#,
    )
    .unwrap();
    let out = cli(dir.path())
        .args(["specs", "install", "demo.toml"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let dest = dir.path().join("specs/demo.toml");
    let source = fs::read(&file).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), source);
    fs::write(&file, "untrusted = true").unwrap();
    assert!(
        !cli(dir.path())
            .args(["specs", "install", "demo.toml"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read(dest).unwrap(), source);
    fs::write(dir.path().join("bad.toml"), "script = 'echo hi'").unwrap();
    assert!(
        !cli(dir.path())
            .args(["specs", "install", "bad.toml"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!dir.path().join("specs/bad.toml").exists());
}

#[test]
fn script_choices_read_project_data_only() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    fs::write(dir.path().join("package.json"),r#"{"name":"demo","scripts":{"dev":"echo secret > must-not-run","test:unit":"echo ignored"}}"#).unwrap();
    let out = cli(dir.path())
        .args(["guide", "运行项目脚本", "--json", "--choices"])
        .output()
        .unwrap();
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        data[0]["choices"]["script"]["values"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "test:unit"),
        "{data}"
    );
    assert!(!String::from_utf8(out.stdout).unwrap().contains("secret"));
    assert!(!dir.path().join("must-not-run").exists());
}

#[test]
fn doctor_does_not_recommend_continuing_in_a_crashed_shell() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    fs::write(
        dir.path().join("adapter.json"),
        r#"{"editor_exit_code":3762504530,"disabled_reason":"0xE0434352"}"#,
    )
    .unwrap();
    for (lang, message) in [("en-US", "The shell exited"), ("zh-CN", "Shell 已退出")] {
        let out = cli(dir.path())
            .env("BLUEBERRY_SESSION_DIR", dir.path())
            .env("BLUEBERRY_LANG", lang)
            .args(["doctor", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["recovery"]["editor_exit_code"], 0xe0434352u32);
        assert_eq!(
            data["recovery"]["reference"],
            "https://github.com/PowerShell/PowerShell/issues/28299"
        );
        let hint = if lang == "en-US" {
            "The exit code alone"
        } else {
            "仅凭退出码"
        };
        assert!(data["recovery"]["check"].as_str().unwrap().contains(hint));
        let plain = cli(dir.path())
            .env("BLUEBERRY_SESSION_DIR", dir.path())
            .env("BLUEBERRY_LANG", lang)
            .arg("doctor")
            .output()
            .unwrap();
        assert!(plain.status.success());
        let notice = String::from_utf8(plain.stdout).unwrap();
        assert!(notice.contains("0xE0434352") && notice.contains(hint));
        assert!(notice.contains("Ctrl+C") && notice.contains("#28299"));
        let restore = data["recovery"]["restore"].as_str().unwrap();
        let advice = if lang == "en-US" {
            "Check the last command's effects"
        } else {
            "检查上一条命令是否已经生效"
        };
        assert!(restore.starts_with(message));
        assert!(restore.contains(advice) && notice.contains(advice));
    }
}

#[test]
fn doctor_does_not_attribute_other_exit_codes_to_a_ctrl_c_race() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    fs::write(
        dir.path().join("adapter.json"),
        r#"{"editor_exit_code":513,"disabled_reason":"exit after Ctrl+C"}"#,
    )
    .unwrap();
    for args in [&["doctor"][..], &["doctor", "--json"]] {
        let out = cli(dir.path())
            .env("BLUEBERRY_SESSION_DIR", dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(!String::from_utf8(out.stdout).unwrap().contains("28299"));
    }
}

#[test]
fn doctor_reads_session_health_without_exposing_command_lines() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    fs::write(
        dir.path().join("adapter.json"),
        r#"{"disabled_reason":"session pipe disconnected","host_mode":"direct"}"#,
    )
    .unwrap();
    fs::write(dir.path().join("data-sources.json"), r#"{"command_index":{"complete":false,"reused_directories":4},"provider":"git.branch","lanes":[],"line":"private-text"}"#).unwrap();
    let out = cli(dir.path())
        .env("BLUEBERRY_SESSION_DIR", dir.path())
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["command_index"]["reused_directories"], 4);
    assert_eq!(data["recovery"]["action"], "blueberry run --no-profile");
    assert_eq!(data["providers"]["active"], "git.branch");
    assert!(!data.to_string().contains("private-text"));
}

#[test]
fn typed_workflows_are_searchable_and_preview_only() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), "").unwrap();
    for (query, expected) in [
        ("撤销上一次提交但保留修改", "git reset --soft HEAD~1"),
        ("jcdmzl", "cargo clippy"),
        ("chakanmuluNeiRong", "Get-ChildItem"),
        ("list python packages", "python -m pip list"),
        ("npm-outdated", "npm outdated"),
    ] {
        let out = cli(dir.path())
            .args(["guide", query, "--json"])
            .output()
            .unwrap();
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data[0]["command"], expected, "{query} {data}");
    }
    let out = cli(dir.path())
        .args(["guide", "ps-hash", "--set", "path=中文 文件.txt", "--json"])
        .output()
        .unwrap();
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        data[0]["command"],
        "Get-FileHash -Algorithm SHA256 -LiteralPath '中文 文件.txt'"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
