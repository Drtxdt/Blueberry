use blueberry::{
    command::CommandModel,
    inspect::{Inspection, inspect},
    spec_catalog::Catalog,
};
fn report(line: &str, cwd: Option<&std::path::Path>) -> Inspection {
    inspect(
        CommandModel::parse(line, line.len(), Catalog::builtin()).unwrap(),
        cwd,
    )
}
#[test]
fn advisory_checks_respect_option_semantics() {
    for (line, code) in [
        ("cargo test --release -p", "missing_value"),
        ("git merge --ff --no-ff", "conflict"),
        ("git merge --strategy-option ours", "requires"),
        ("cargo test --color orange", "invalid_choice"),
        ("git log --one --graph", "unknown_option"),
        ("docker run -p 80 nginx", "automatic_port"),
    ] {
        let r = report(line, None);
        assert!(r.diagnostics.iter().any(|d| d.code == code), "{line} {r:?}");
        if code == "automatic_port" {
            assert!(r.diagnostics.iter().all(|d| d.severity == "info"))
        }
    }
    for line in [
        "docker compose up -d",
        "npm run",
        "git switch --detach",
        "docker run -p 8080:80 nginx",
        "git log --color",
    ] {
        let r = report(line, None);
        assert!(
            !r.diagnostics.iter().any(|d| d.severity == "error"),
            "{line} {r:?}"
        );
    }
}
#[test]
fn manifest_evidence_only() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = Some(dir.path());
    let diagnostic = |s: &str| {
        report(s, cwd)
            .diagnostics
            .iter()
            .any(|d| d.code == "project_resource")
    };
    assert!(!diagnostic("npm run missing"));
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"dev":"unused"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname='demo'\nversion='1.0.0'\n[features]\nfast=[]",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("compose.yaml"),
        "services:\n  web:\n    image: app",
    )
    .unwrap();
    for line in [
        "npm run missing",
        "pnpm run missing",
        "cargo test --features slow",
        "docker compose up api",
    ] {
        assert!(diagnostic(line), "{line}: {:?}", report(line, cwd));
    }
    for line in [
        "npm run dev",
        "npm run missing --if-present",
        "cargo test --features=fast",
        "docker compose up web",
    ] {
        assert!(!diagnostic(line), "{line}");
    }
}
#[test]
fn fifty_chinese_contexts_and_structured_cli() {
    let mut names = std::collections::BTreeSet::new();
    for line in include_str!("../specs/knowledge.zh.txt").lines() {
        let context = line.split('|').next().unwrap();
        assert!(names.insert(context));
        let r = report(context, None);
        assert!(
            r.help.is_some_and(|h| h.url.starts_with("https://")
                && report(h.example, None).model.context.starts_with(context)
                && !h.caution.is_empty()),
            "{context}"
        );
    }
    assert_eq!(names.len(), 50);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_blueberry"))
        .args([
            "inspect",
            "--line",
            "Get-Content '文件' | Select-String -Pattern",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let r: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(r["context"], "Select-String");
    assert_eq!(r["diagnostics"][0]["code"], "missing_value");
}
