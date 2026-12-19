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

fn interpreter_root(query: &ProjectQuery) -> Option<PathBuf> {
    for key in ["VIRTUAL_ENV", "CONDA_PREFIX", "PYTHONHOME"] {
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

fn modules(query: &ProjectQuery, stop: &AtomicBool) -> ProviderResult {
    let mut result = ProviderResult::default();
    let mut roots = vec![query.cwd.clone()];
    if let Some(path) = query.environment.get("PYTHONPATH") {
        roots.extend(
            std::env::split_paths(path)
                .filter(|p| p.is_absolute())
                .take(32),
        );
    }
    if let Some(root) = interpreter_root(query) {
        for lib in library_dirs(&root) {
            roots.extend([lib.join("site-packages"), lib.join("dist-packages"), lib]);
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
    for dir in roots {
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
            if !module_name(module) || seen.contains(module) {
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
        return modules(query, cancelled_flag);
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

pub(super) fn collect_conda(query: &ProjectQuery, _: &AtomicBool) -> ProviderResult {
    let mut result = ProviderResult::default();
    let mut roots = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    let mut envs = BTreeSet::new();
    let vars = &query.environment;
    for key in ["CONDA_ROOT", "MAMBA_ROOT_PREFIX"] {
        if let Some(p) = vars.get(key) {
            roots.insert(PathBuf::from(p));
        }
    }
    if let Some(exe) = vars.get("CONDA_EXE").map(Path::new)
        && let Some(root) = exe.parent().and_then(Path::parent)
    {
        roots.insert(root.to_owned());
    }
    if let Some(prefix) = vars.get("CONDA_PREFIX").map(Path::new) {
        if let Some(dir) = prefix.parent().filter(|p| p.ends_with("envs")) {
            dirs.insert(dir.to_owned());
            if let Some(root) = dir.parent() {
                roots.insert(root.to_owned());
            }
        } else if vars.get("CONDA_DEFAULT_ENV").is_none_or(|s| s == "base") {
            roots.insert(prefix.to_owned());
        }
        if prefix.join("conda-meta").is_dir()
            && let Some(active) = vars.get("CONDA_DEFAULT_ENV")
        {
            envs.insert(active.clone());
        }
    }
    if let Some(path) = vars.get("CONDA_ENVS_PATH") {
        dirs.extend(std::env::split_paths(path));
    }
    for root in roots.into_iter().filter(|p| p.is_absolute()) {
        if root.join("conda-meta").is_dir() {
            envs.insert("base".to_owned());
        }
        dirs.insert(root.join("envs"));
    }
    if let Some(home) = vars
        .get("HOME")
        .or_else(|| vars.get("USERPROFILE"))
        .map(Path::new)
        && home.is_absolute()
        && (vars.contains_key("CONDA_EXE") || !dirs.is_empty())
    {
        let dir = home.join(".conda");
        dirs.insert(dir.join("envs"));
        let file = dir.join("environments.txt");
        if let Ok(data) = read_limited(&file, MANIFEST_LIMIT) {
            add_watch_path(&mut result, &file);
            for path in data.lines().take(512).map(Path::new) {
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
    for dir in dirs.into_iter().filter(|p| p.is_absolute()).take(64) {
        add_watch_path(&mut result, &dir);
        if let Ok(entries) = fs::read_dir(dir) {
            envs.extend(
                entries
                    .flatten()
                    .take(2048)
                    .filter(|e| e.path().join("conda-meta").is_dir())
                    .filter_map(|e| e.file_name().into_string().ok()),
            );
        }
    }
    if active_scope(query, "conda") == "packages" {
        if let Some(prefix) = query.environment.get("CONDA_PREFIX") {
            let dir = PathBuf::from(prefix).join("conda-meta");
            add_watch_path(&mut result, &dir);
            if let Ok(entries) = fs::read_dir(dir) {
                let packages = entries
                    .flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter_map(|n| n.strip_suffix(".json").map(str::to_owned))
                    .map(|n| n.rsplitn(3, '-').last().unwrap_or(&n).to_owned());
                add_values(
                    &mut result,
                    packages,
                    "当前 Conda 环境已安装包",
                    "conda.package",
                    &query.prefix,
                );
            }
        }
    } else {
        add_values(
            &mut result,
            envs,
            "本机 Conda 环境",
            "conda.environment",
            &query.prefix,
        );
    }
    result.finish()
}
