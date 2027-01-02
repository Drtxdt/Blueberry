use std::{fs, process::Command};
use tempfile::tempdir;

#[cfg(windows)]
#[test]
fn standalone_preparation_needs_no_shell_or_user_profile() {
    let home = tempdir().unwrap();
    let temp = home.path().join("临时 cache");
    fs::create_dir(&temp).unwrap();
    let profile = home.path().join("profile.ps1");
    fs::write(&profile, "# preserve").unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_blueberry"))
            .args(["startup", "prepare"])
            .args(args)
            .current_dir(home.path())
            .env("BLUEBERRY_TEST_SHELL", home.path().join("absent.exe"))
            .env("APPDATA", home.path().join("roaming"))
            .env("LOCALAPPDATA", home.path().join("local"))
            .env("USERPROFILE", home.path())
            .env("TEMP", &temp)
            .env("TMP", &temp)
            .output()
            .unwrap()
    };
    assert!(!invoke(&["--profile", "profile.ps1"]).status.success());
    assert!(!invoke(&["--owned-only"]).status.success());
    assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
    for _ in 0..2 {
        let output = invoke(&[]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read_dir(temp.join("blueberry-runtime"))
                .unwrap()
                .count(),
            2
        );
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 2);
        assert_eq!(fs::read_to_string(&profile).unwrap(), "# preserve");
    }
}

#[cfg(windows)]
#[test]
fn development_launcher_is_isolated_and_rejects_an_existing_directory() {
    let temporary = tempdir().unwrap();
    let candidate = temporary.path().join("并行测试 Blueberry");
    let managed = temporary.path().join("managed");
    let install = || {
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/scripts/prepare-development.ps1"
            ))
            .args(["-Source", env!("CARGO_BIN_EXE_blueberry"), "-Destination"])
            .arg(&candidate)
            .env("APPDATA", &managed)
            .env("LOCALAPPDATA", &managed)
            .output()
            .unwrap()
    };
    let result = install();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let launcher = fs::read_to_string(candidate.join("Blueberry-Dev.cmd")).unwrap();
    assert!(launcher.contains(r#""%~dp0blueberry-dev.exe" run --host-mode direct %*"#));
    let config = candidate.join("config/config.toml");
    let mut settings = fs::read_to_string(&config).unwrap();
    assert!(settings.contains("observe = false") && settings.contains("record = false"));
    settings.push_str("\n# User setting\n");
    fs::write(&config, &settings).unwrap();
    assert!(!install().status.success());
    assert_eq!(fs::read_to_string(&config).unwrap(), settings);
    let output = Command::new(candidate.join("blueberry-dev.exe"))
        .args(["doctor", "--json"])
        .env("APPDATA", &managed)
        .env("LOCALAPPDATA", &managed)
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["valid"], true);
    for (key, expected) in [("config", config), ("cache", candidate.join("cache"))] {
        let actual = std::path::Path::new(report[key].as_str().unwrap());
        assert_eq!(
            actual.canonicalize().unwrap(),
            expected.canonicalize().unwrap()
        );
    }
    assert!(!managed.join("Blueberry").exists());
}

#[test]
fn json_completion_preserves_fields_and_uses_custom_chinese_descriptions() {
    let temporary = tempdir().unwrap();
    let path = temporary.path().join("config.toml");
    fs::write(
        &path,
        "[descriptions]\n\"git log --oneline\" = \"逐条显示提交\"\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_blueberry"))
        .args([
            "--config",
            path.to_str().unwrap(),
            "complete",
            "--line",
            "git log --o",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(result["replace_start"].is_number());
    assert!(result["replace_end"].is_number());
    assert!(result["incomplete"].is_boolean());
    let candidate = result["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["label"] == "--oneline")
        .unwrap();
    assert_eq!(candidate["description"], "逐条显示提交");
    assert_eq!(candidate["insert_text"], "--oneline");
    assert!(candidate["kind"].is_string());
}

#[test]
fn complete_explain_json_reports_context_catalog_and_candidate_sources() {
    let temporary = tempdir().unwrap();
    let config = temporary.path().join("config.toml");
    fs::write(
        &config,
        "[completion]\ndynamic = false\n[learning]\nenabled = false\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_blueberry"))
        .args([
            "--config",
            config.to_str().unwrap(),
            "complete",
            "--line",
            "git log --o",
            "--json",
            "--explain",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["explain"]["context"]["command"], "git");
    assert_eq!(result["explain"]["context"]["prefix"], "--o");
    assert!(result["explain"]["catalog"]["directory"].is_string());
    assert!(result["explain"]["matching"]["candidates"].is_array());
    assert!(
        result["explain"]["matching"]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|candidate| candidate["source"] == "builtin")
    );
}

#[test]
fn specs_check_and_list_json_expose_validation_and_sources() {
    let temporary = tempdir().unwrap();
    let specs = temporary.path().join("specs");
    fs::create_dir_all(&specs).unwrap();
    fs::write(specs.join("valid.toml"), "schema_version = 1\n").unwrap();

    let check = Command::new(env!("CARGO_BIN_EXE_blueberry"))
        .args([
            "specs",
            "check",
            "--directory",
            specs.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let check_json: serde_json::Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(check_json["valid"], true);
    assert_eq!(check_json["files"][0]["valid"], true);

    let list = Command::new(env!("CARGO_BIN_EXE_blueberry"))
        .args([
            "specs",
            "list",
            "--directory",
            specs.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let list_json: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert!(list_json["count"].as_u64().unwrap_or_default() > 0);
    assert!(
        list_json["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["source"] == "builtin")
    );
}

#[test]
fn specs_check_returns_failure_and_diagnostic_for_invalid_schema() {
    let temporary = tempdir().unwrap();
    let specs = temporary.path().join("specs");
    fs::create_dir_all(&specs).unwrap();
    fs::write(specs.join("broken.toml"), "schema_version = 2\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_blueberry"))
        .args([
            "specs",
            "check",
            "--directory",
            specs.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["valid"], false);
    assert!(!result["diagnostics"].as_array().unwrap().is_empty());
}
