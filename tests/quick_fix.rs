use blueberry::fix::suggest;
#[test]
fn fifty_errors_require_the_correct_context_and_real_evidence() {
    // These examples are separate from the rule table. Never execute one in tests.
    let samples = r#"git.repo|git status|fatal: not a git repository (or any parent)
git.upstream|git push|fatal: The current branch topic has no upstream branch.
git.reject|git push|! [rejected] main -> main (non-fast-forward)
git.refspec|git push|error: src refspec missing does not match any
git.conflict|git merge main|Automatic merge failed; fix conflicts and then commit the result.
git.dirty|git switch topic|Your local changes to the following files would be overwritten by checkout:
git.badref|git switch topic|fatal: invalid reference: topic
git.duplicate|git switch -c main|fatal: a branch named 'main' already exists
git.identity|git commit|Author identity unknown
git.empty|git commit|nothing to commit, working tree clean
git.diverged|git pull|fatal: Need to specify how to reconcile divergent branches.
git.unmerged|git pull|Pulling is not possible because you have unmerged files.
npm.script|npm run dev|npm error Missing script: "dev"
npm.manifest|npm install|npm error enoent Could not read package.json
npm.peer|npm install|npm error ERESOLVE unable to resolve dependency tree
npm.registry|npm install sample|npm error code E404
npm.lock|npm ci|npm ci can only install packages when your package.json and package-lock.json are in sync.
pnpm.script|pnpm run dev|ERR_PNPM_NO_SCRIPT Missing script: dev
pnpm.lock|pnpm install|ERR_PNPM_OUTDATED_LOCKFILE Cannot install with frozen lockfile
pnpm.root|pnpm add foo|ERR_PNPM_ADDING_TO_ROOT Running this command will add the dependency to the workspace root
pnpm.manifest|pnpm install|ERR_PNPM_NO_IMPORTER_MANIFEST_FOUND No package.json
cargo.manifest|cargo build|error: could not find Cargo.toml in this directory
cargo.feature|cargo test --features fast|the package demo does not contain this feature: fast
cargo.package|cargo test -p missing|package ID specification missing did not match any packages
cargo.test|cargo test --test api|error: no test target named api in default-run packages
cargo.bin|cargo run --bin client|error: no bin target named client
cargo.multi|cargo run|error: cargo run could not determine which binary to run
cargo.lock|cargo build --locked|the lock file needs to be updated but --locked was passed
cargo.tool|cargo x|error: no such command: x
docker.daemon|docker ps|Cannot connect to the Docker daemon at unix:///var/run/docker.sock
docker.name|docker run --name web image|Conflict. The container name "/web" is already in use by container "..."
docker.port|docker run -p 80:80 nginx|Bind for 0.0.0.0:80 failed: port is already allocated
docker.image|docker pull demo|Error response from daemon: pull access denied for demo
docker.container|docker logs api|Error: No such container: api
compose.service|docker compose up api|no such service: api
compose.file|docker compose up|no configuration file provided: not found
python.import|python app.py|ModuleNotFoundError: No module named 'requests'
python.file|python app.py|python: can't open file app.py
python.syntax|python app.py|SyntaxError: invalid syntax
pip.version|pip install demo|ERROR: No matching distribution found for demo
pip.managed|pip install demo|error: externally-managed-environment
pip.requirements|pip install -r req.txt|ERROR: Could not open requirements file: req.txt
uv.env|uv pip install demo|error: No virtual environment found
uv.resolve|uv sync|No solution found when resolving dependencies
ps.path|Get-Content test|Cannot find path 'test' because it does not exist.
ps.parameter|Get-ChildItem -abc|A parameter cannot be found that matches parameter name 'abc'.
ps.module|Import-Module foo|The specified module 'foo' was not loaded because no valid module file was found
ps.process|Get-Process foo|Cannot find a process with the name "foo"
ps.access|Get-Content test|Access to the path 'test' is denied.
ps.regex|Select-String -Pattern '['|The string [ is not a valid regular expression"#;
    let mut seen = std::collections::BTreeSet::new();
    for case in samples.lines() {
        let mut p = case.split('|');
        let (id, line, error) = (p.next().unwrap(), p.next().unwrap(), p.next().unwrap());
        assert!(seen.insert(id));
        let rows = suggest(line, &format!("{error}; echo UNTRUSTED"));
        assert_eq!(rows.len(), 1, "{line}: {rows:?}");
        let row = &rows[0];
        assert_eq!(row.id, id);
        assert!(!row.details().contains("UNTRUSTED") && row.source.starts_with("https://"));
        assert!(
            row.command
                .as_ref()
                .is_none_or(|s| !s.contains("UNTRUSTED") && !s.contains([';', '\n', '&', '|']))
        );
        for (cmd, evidence) in [
            (line, ""),
            (line, "something unrelated"),
            ("Get-Help", error),
            ("", error),
        ] {
            assert!(suggest(cmd, evidence).is_empty(), "{cmd} and {evidence}");
        }
    }
    assert_eq!(seen.len(), 50);
    assert_eq!(include_str!("../specs/fixes.zh.txt").lines().count(), 100);
    assert!(
        suggest("docker compose -f prod.yml up bad", "no such service: bad")[0]
            .command
            .is_none()
    );
    assert!(suggest("git push ; echo another", "has no upstream branch").is_empty());
}

#[test]
fn linux_evidence_needs_a_matching_command_and_never_copies_error_text() {
    use blueberry::fix::suggest_for;
    use blueberry_cli::Shell;
    let mut ids = std::collections::BTreeSet::new();
    for row in include_str!("fixtures/unix-fixes.txt").lines() {
        let mut f = row.split('|');
        let id = f.next().unwrap();
        let line = f.next().unwrap();
        let error = f.next().unwrap();
        assert!(ids.insert(id));
        for sh in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let suggestions = suggest_for(line, &format!("{error}; echo UNTRUSTED"), sh);
            assert_eq!(suggestions.len(), 1, "{sh:?} {line} {suggestions:?}");
            let s = &suggestions[0];
            assert_eq!(s.id, id);
            assert!(!s.details().contains("UNTRUSTED") && s.source.starts_with("https://"));
            assert!(
                s.command
                    .as_ref()
                    .is_none_or(|cmd| !cmd.contains("UNTRUSTED") && !cmd.contains([';', '|', '&']))
            );
            for (cmd, evidence) in [(line, ""), (line, "unrelated"), ("pwd", error), ("", error)] {
                assert!(
                    suggest_for(cmd, evidence, sh).is_empty(),
                    "{cmd} {evidence}"
                );
            }
        }
    }
    assert_eq!(ids.len(), 50);
}

#[test]
fn every_fix_has_a_matching_english_entry() {
    let ids = |s: &'static str| {
        s.lines()
            .map(|l| l.split_once('|').unwrap().0)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(
        ids(include_str!("../specs/fixes.zh.txt")),
        ids(include_str!("../specs/fixes.en.txt"))
    );
    let mut row = suggest("git status", "fatal: not a git repository").remove(0);
    let cmd = row.command.clone();
    row.english();
    assert_eq!(row.command, cmd);
    assert!(row.details().contains("Git repository"));
}
