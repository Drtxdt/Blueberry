use std::{fs, path::Path, process::Command};
fn cli(dir: &Path, args: &[&str], success: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_blueberry"))
        .current_dir(dir)
        .args(["--config", "settings.toml"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        success,
        "{args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
#[test]
fn author_validate_exercise_install_and_complete() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(cwd.join("settings.toml"), "[specs]\ndirectory='specs'\n").unwrap();
    cli(cwd, &["specs", "init", "berry-cli"], true);
    cli(cwd, &["specs", "init", "berry-cli"], false);
    for action in ["validate", "test", "install"] {
        cli(cwd, &["specs", action, "berry-cli.toml"], true);
    }
    fs::write(
        cwd.join("package.json"),
        r#"{"scripts":{"build-all":"unused"}}"#,
    )
    .unwrap();
    let result = cli(cwd, &["complete", "--line", "berry-cli bu", "--json"], true);
    assert!(
        result.contains("build-all") && !result.contains("unused"),
        "{result}"
    );
    cli(cwd, &["specs", "check"], true);
    assert!(cli(cwd, &["specs", "list"], true).contains("berry-cli"));
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/specs/dev-tools.toml");
    assert_eq!(
        blueberry::spec_catalog::sdk_check(&example, true).unwrap(),
        4
    );
}
#[test]
fn rejects_unsafe_and_unbound_sources_and_failing_cases() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("case.toml");
    let base = include_str!("../examples/specs/my-cli.toml");
    for text in [
        base.replace("package.json", "../app.json"),
        base.replace("package.json", "//server/a"),
        base.replace("kind = \"json\"", "kind = \"lua\""),
        base.replace("key = \"scripts\"", "script = \"node file.js\""),
        base.replace(
            "provider = \"local.my-cli-scripts\"",
            "provider = \"local.missing\"",
        ),
        base.replace(
            "kind = \"json\"",
            "kind = \"builtin\"\nbuiltin = \"docker.remote.container\"",
        ),
        base.replace("expect = [\"build\"]", "expect = [\"nonexistent\"]"),
    ] {
        fs::write(&path, text).unwrap();
        assert!(blueberry::spec_catalog::sdk_check(&path, true).is_err());
    }
}
