//! Provider implementations; shared policy remains in the parent module.
use super::*;

fn library_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join("Lib")];
    if let Ok(entries) = fs::read_dir(root.join("lib")) {
        for e in entries.flatten().take(4096) {
            if e.file_name()
                .to_str()
                .and_then(|s| s.strip_prefix("python3."))
                .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            {
                dirs.push(e.path());
            }
        }
    }
    dirs
}

fn interpreter_root(query: &ProjectQuery, ignore_python_env: bool) -> Option<PathBuf> {
    for key in ["VIRTUAL_ENV", "CONDA_PREFIX", "PYTHONHOME"] {
        if ignore_python_env && key == "PYTHONHOME" {
            continue;
        }
        if let Some(root) = query
            .environment
            .get(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return Some(root);
        }
    }
    let name = executable_stem(&query.command);
    if !matches!(name.as_str(), "python" | "python3") {
        return None;
    }
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name
    };
    for dir in std::env::split_paths(query.environment.get("PATH")?).take(256) {
        if !dir.is_absolute() || !dir.join(&file).is_file() {
            continue;
        }
        return if cfg!(windows) {
            Some(dir)
        } else {
            dir.parent().map(Path::to_owned)
        };
    }
    None
}

fn module_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_alphabetic())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

pub(super) fn modules(
    query: &ProjectQuery,
    stop: &AtomicBool,
    matches: impl Fn(&str) -> bool,
) -> ProviderResult {
    let mut result = ProviderResult::default();
    // Only interpreter flags before -m affect discovery. Do not execute a
    // module, .pth file or environment activation script to resolve sys.path.
    let has = |flag: &str| {
        query
            .args
            .iter()
            .take_while(|a| *a != "-m")
            .any(|a| a == flag)
    };
    let isolated = has("-I");
    let ignore_env = isolated || has("-E");
    let skip_site = has("-S");
    let safe_path = isolated
        || has("-P")
        || (!ignore_env
            && query
                .environment
                .get("PYTHONSAFEPATH")
                .is_some_and(|v| !v.is_empty()));
    let mut roots = Vec::new();
    if !safe_path {
        roots.push(query.cwd.clone());
    }
    if !ignore_env && let Some(path) = query.environment.get("PYTHONPATH") {
        roots.extend(
            std::env::split_paths(path)
                .filter(|p| p.is_absolute())
                .take(32),
        );
    }
    if let Some(root) = interpreter_root(query, ignore_env) {
        if !skip_site {
            roots.push(root.join("lib/python3/dist-packages"));
        }
        for lib in library_dirs(&root) {
            if !skip_site {
                roots.extend([lib.join("site-packages"), lib.join("dist-packages")]);
            }
            roots.push(lib);
        }
        // venv installs its own packages but uses the base interpreter's stdlib.
        if let Ok(config) = read_limited(&root.join("pyvenv.cfg"), 16384)
            && let Some(home) = config
                .lines()
                .filter_map(|l| l.split_once('='))
                .find_map(|(k, v)| (k.trim() == "home").then(|| PathBuf::from(v.trim())))
            && home.is_absolute()
        {
            let base = if home.ends_with("bin") {
                home.parent().unwrap_or(&home)
            } else {
                &home
            };
            roots.extend(library_dirs(base));
        }
    }
    let mut seen = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for dir in roots {
        if !visited.insert(dir.clone()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        add_watch_path(&mut result, &dir);
        for entry in entries.flatten().take(8192) {
            if cancelled(stop) {
                result.incomplete = true;
                return result;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let module = name.strip_suffix(".py").unwrap_or(&name);
            // NAME is already available from readdir. A stat of every
            // package's __main__.py is expensive on WSL-mounted directories.
            if !matches(module) || !module_name(module) || seen.contains(module) {
                continue;
            }
            let file = entry.path();
            if if name.ends_with(".py") {
                file.is_file()
            } else {
                file.join("__main__.py").is_file()
            } {
                seen.insert(module.to_owned());
            }
        }
    }
    add_values(
        &mut result,
        seen,
        "当前解释器的可运行模块",
        "python.module",
        &query.prefix,
    );
    result.finish()
}

pub(super) fn collect_python(query: &ProjectQuery, cancelled_flag: &AtomicBool) -> ProviderResult {
    if active_scope(query, "python") == "modules" {
        return modules(query, cancelled_flag, |name| {
            prefix_matches(name, &query.prefix)
        });
    }
    let mut result = ProviderResult::default();
    if (active_scope(query, "python") == "dependencies"
        || matches!(executable_stem(&query.command).as_str(), "pip" | "pip3"))
        && let Some(root) = query
            .environment
            .get("VIRTUAL_ENV")
            .or_else(|| query.environment.get("CONDA_PREFIX"))
    {
        let root = PathBuf::from(root);
        let candidates = library_dirs(&root)
            .into_iter()
            .map(|d| d.join("site-packages"))
            .chain([root.join("lib")]);
        for dir in candidates {
            add_watch_path(&mut result, &dir);
            if let Ok(entries) = fs::read_dir(dir) {
                let packages = entries.flatten().filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    name.strip_suffix(".dist-info")
                        .or_else(|| name.strip_suffix(".egg-info"))
                        .map(|n| n.split('-').next().unwrap_or(n).replace('_', "-"))
                });
                add_values(
                    &mut result,
                    packages,
                    "当前 Python 环境已安装包",
                    "python.installed",
                    &query.prefix,
                );
            }
        }
    }

    let Some(manifest) = find_upwards(&query.cwd, "pyproject.toml") else {
        if active_scope(query, "python") == "tests"
            && let Some(config) = find_upwards(&query.cwd, "pytest.ini")
                .or_else(|| find_upwards(&query.cwd, "setup.cfg"))
        {
            result.project_root = config.parent().map(Path::to_path_buf);
            python_test_paths(
                query,
                &config,
                &toml::Value::Table(Default::default()),
                &mut result,
                cancelled_flag,
            );
        }
        return result;
    };
    result.project_root = manifest.parent().map(Path::to_path_buf);
    add_watch_path(&mut result, &manifest);
    if cancelled(cancelled_flag) {
        result.incomplete = true;
        return result;
    }
    let value = match read_limited(&manifest, MANIFEST_LIMIT)
        .map_err(|error| error.to_string())
        .and_then(|text| toml::from_str::<toml::Value>(&text).map_err(|error| error.to_string()))
    {
        Ok(value) => value,
        Err(error) => {
            result
                .diagnostics
                .push(format!("无法读取 Python 项目清单：{error}"));
            return result.finish();
        }
    };
    match active_scope(query, "python") {
        "tests" => python_test_paths(query, &manifest, &value, &mut result, cancelled_flag),
        "groups" => {
            let groups = value
                .get("dependency-groups")
                .and_then(toml::Value::as_table)
                .into_iter()
                .flat_map(|table| table.keys().cloned());
            add_values(
                &mut result,
                groups,
                "Python 依赖组",
                "python.group",
                &query.prefix,
            );
        }
        "environments" => {
            let project = manifest.parent().unwrap_or(&query.cwd);
            let mut environments = vec![project.join(".venv")];
            if let Some(active) = query.environment.get("VIRTUAL_ENV") {
                environments.push(active.into());
            }
            for environment in environments {
                add_watch_path(&mut result, &environment.join("pyvenv.cfg"));
                if environment.is_dir() {
                    if !environment.join("pyvenv.cfg").is_file() {
                        result.diagnostics.push(format!(
                            "Python 环境缺少 pyvenv.cfg：{}",
                            environment.display()
                        ));
                        continue;
                    }
                    add_values(
                        &mut result,
                        [environment.display().to_string()],
                        "Python 虚拟环境",
                        "python.environment",
                        &query.prefix,
                    );
                }
            }
        }
        scope if scope == "scripts" || query.args.iter().any(|a| a == "run") => {
            let scripts = value
                .get("project")
                .and_then(|v| v.get("scripts"))
                .and_then(toml::Value::as_table)
                .into_iter()
                .flat_map(|t| t.keys().cloned())
                .chain(
                    value
                        .get("tool")
                        .and_then(|v| v.get("poetry"))
                        .and_then(|v| v.get("scripts"))
                        .and_then(toml::Value::as_table)
                        .into_iter()
                        .flat_map(|t| t.keys().cloned()),
                );
            add_values(
                &mut result,
                scripts,
                "Python 项目脚本",
                "python.script",
                &query.prefix,
            );
        }
        _ => {
            let dependencies = value
                .get("project")
                .and_then(|v| v.get("dependencies"))
                .and_then(toml::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
                .filter_map(|s| s.split([' ', '<', '>', '=', '[', ';']).next())
                .map(str::to_owned);
            add_values(
                &mut result,
                dependencies,
                "pyproject.toml 依赖",
                "python.dependency",
                &query.prefix,
            );
        }
    }
    result.finish()
}

/// Resolve an explicit target without invoking Conda or a project's Python.
/// An unknown name must not leak the active environment's packages into a
/// command that will change a different environment.
fn conda_target(query: &ProjectQuery, roots: &[PathBuf], dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut selected = None;
    let mut args = query.args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        let (option, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(option, "-n" | "--name" | "-p" | "--prefix") {
            continue;
        }
        let value = inline.or_else(|| args.next())?.trim_matches(['\'', '"']);
        if value.is_empty() || selected.is_some() || value.starts_with('-') {
            return None;
        }
        selected = Some((option, value));
    }
    let vars = &query.environment;
    let active = vars
        .get("CONDA_PREFIX")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let Some((opt, value)) = selected else {
        return active.or_else(|| roots.first().cloned());
    };
    if matches!(opt, "--prefix" | "-p") {
        return Some(query.cwd.join(value));
    }
    if matches!(value, "." | "..") || value.contains(['/', '\\', ':']) {
        return None;
    }
    if value == "base" {
        return roots
            .iter()
            .find(|p| p.join("conda-meta").is_dir())
            .cloned();
    }
    dirs.iter()
        .take(64)
        .map(|d| d.join(value))
        .find(|p| p.join("conda-meta").is_dir())
        .or_else(|| active.filter(|_| vars.get("CONDA_DEFAULT_ENV").is_some_and(|n| n == value)))
}

fn conda_packages(query: &ProjectQuery, dir: PathBuf, stop: &AtomicBool) -> ProviderResult {
    let mut result = ProviderResult::default();
    let dir = dir.join("conda-meta");
    add_watch_path(&mut result, &dir);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten().take(16384) {
            if cancelled(stop) {
                result.incomplete = true;
                break;
            }
            let Ok(file) = entry.file_name().into_string() else {
                continue;
            };
            // Metadata names end in -VERSION-BUILD.json; package names may
            // contain hyphens. Ignore state files unrelated to packages.
            let Some(name) = file
                .strip_suffix(".json")
                .and_then(|s| s.rsplitn(3, '-').nth(2))
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            add_values(
                &mut result,
                [name],
                "所选 Conda 环境已安装包",
                "conda.package",
                &query.prefix,
            );
        }
    }
    result.finish()
}

pub(super) fn collect_conda(query: &ProjectQuery, stop: &AtomicBool) -> ProviderResult {
    let vars = &query.environment;
    let mut roots = Vec::new();
    for key in ["CONDA_ROOT", "MAMBA_ROOT_PREFIX"] {
        if let Some(p) = vars.get(key) {
            roots.push(PathBuf::from(p));
        }
    }
    if let Some(exe) = vars.get("CONDA_EXE").map(Path::new)
        && let Some(root) = exe.parent().and_then(Path::parent)
    {
        roots.push(root.to_owned());
    }
    let mut dirs = Vec::new();
    if let Some(path) = vars.get("CONDA_ENVS_PATH") {
        dirs.extend(std::env::split_paths(path).take(64));
    }
    let active = vars
        .get("CONDA_PREFIX")
        .map(Path::new)
        .filter(|p| p.is_absolute());
    if let Some(prefix) = active {
        if let Some(dir) = prefix.parent().filter(|p| p.ends_with("envs")) {
            dirs.push(dir.to_owned());
            if let Some(root) = dir.parent() {
                roots.push(root.to_owned());
            }
        } else if vars.get("CONDA_DEFAULT_ENV").is_none_or(|s| s == "base") {
            roots.push(prefix.to_owned());
        }
    }
    roots.retain(|p| p.is_absolute());
    dirs.extend(roots.iter().map(|root| root.join("envs")));
    let home = vars
        .get("HOME")
        .or_else(|| vars.get("USERPROFILE"))
        .map(Path::new)
        .filter(|p| p.is_absolute() && (vars.contains_key("CONDA_EXE") || !dirs.is_empty()))
        .map(|p| p.join(".conda"));
    if let Some(dir) = &home {
        dirs.push(dir.join("envs"));
    }
    let mut seen = BTreeSet::new();
    dirs.retain(|p| p.is_absolute() && seen.insert(p.clone()));
    if active_scope(query, "conda") == "packages" {
        return conda_target(query, &roots, &dirs)
            .map(|p| conda_packages(query, p, stop))
            .unwrap_or_default();
    }

    let mut result = ProviderResult::default();
    let mut envs = BTreeSet::new();
    if roots.iter().any(|root| root.join("conda-meta").is_dir()) {
        envs.insert("base".to_owned());
    }
    if active.is_some_and(|prefix| prefix.join("conda-meta").is_dir())
        && let Some(name) = vars.get("CONDA_DEFAULT_ENV")
    {
        envs.insert(name.clone());
    }
    if let Some(dir) = home {
        let file = dir.join("environments.txt");
        if let Ok(data) = read_limited(&file, MANIFEST_LIMIT) {
            add_watch_path(&mut result, &file);
            for path in data.lines().take(512).map(Path::new) {
                if cancelled(stop) {
                    result.incomplete = true;
                    return result;
                }
                if path.is_absolute()
                    && path.join("conda-meta").is_dir()
                    && path.parent().is_some_and(|p| p.ends_with("envs"))
                    && let Some(name) = path.file_name().and_then(|s| s.to_str())
                {
                    envs.insert(name.to_owned());
                }
            }
        }
    }
    for dir in dirs.into_iter().take(64) {
        add_watch_path(&mut result, &dir);
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten().take(2048) {
                if cancelled(stop) {
                    result.incomplete = true;
                    return result;
                }
                if entry.path().join("conda-meta").is_dir()
                    && let Ok(name) = entry.file_name().into_string()
                {
                    envs.insert(name);
                }
            }
        }
    }
    add_values(
        &mut result,
        envs,
        "本机 Conda 环境",
        "conda.environment",
        &query.prefix,
    );
    result.finish()
}
