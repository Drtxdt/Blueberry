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

#[test]
fn managed_packages_are_pinned_isolated_and_recoverable() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(cwd.join("settings.toml"), "[specs]\ndirectory='specs'\n").unwrap();
    let call = |args: &[&str], ok| cli(cwd, args, ok);
    for name in ["git", "uv", "cargo", "dev-tools"] {
        assert!(call(&["specs", "search", name], true).contains(name));
        call(&["specs", "add", name], true);
        assert!(call(&["specs", "info", name], true).contains("sha256"));
        call(&["specs", "add", name], false);
        call(&["specs", "disable", name], true);
        assert!(call(&["specs", "info", name], true).contains("disabled"));
        call(&["specs", "enable", name], true);
        call(&["specs", "update"], true);
        call(&["specs", "remove", name], true);
    }
    let v1 = "schema_version=1\nname='fresh'\nversion='1.0'\n[aliases]\nfresh=['ffx']\n[[nodes]]\npath='fresh'\ndescription='初版'\n[[nodes]]\npath='fresh task'\ndescription='本地任务'\n";
    let v2 = v1.replace("1.0", "2.0").replace("fresh task", "fresh tree");
    fs::write(cwd.join("one.toml"), v1).unwrap();
    fs::write(cwd.join("two.toml"), &v2).unwrap();
    call(&["specs", "add", "https://example.invalid/pkg.toml"], false);
    call(&["specs", "add", "one.toml", "--sha256", "fake"], false);
    call(&["specs", "add", "one.toml"], true);
    let edit = |line| call(&["complete", "--line", line, "--json"], true);
    assert!(edit("ffx ta").contains("task"));
    for source in ["missing.toml", "file:///bad", "http://example.invalid/test"] {
        call(&["specs", "update", "fresh", "--from", source], false);
        assert!(edit("ffx ta").contains("task"));
    }
    fs::write(
        cwd.join("conflict.toml"),
        v2.replace("name='fresh'", "name='collision'"),
    )
    .unwrap();
    call(&["specs", "add", "conflict.toml"], false);
    call(&["specs", "update", "fresh", "--from", "two.toml"], true);
    assert!(edit("ffx tr").contains("tree"));
    call(&["specs", "rollback", "fresh"], true);
    assert!(edit("ffx ta").contains("task"));
    let path = cwd.join("specs/bbpkg-fresh.toml");
    fs::write(
        &path,
        fs::read_to_string(&path).unwrap().replace("初版", "擅改"),
    )
    .unwrap();
    call(&["specs", "check"], false);
    call(&["specs", "remove", "fresh"], false);
    assert!(path.exists());
}
