//! Read only the sourced ament overlay. Do not start ros2, load launch files,
//! import Python, enumerate the network or run a daemon on the editing path.
use super::*;

fn package(s: &str) -> bool {
    !s.is_empty()
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

fn executable(path: &Path) -> bool {
    let Ok(m) = fs::metadata(path) else {
        return false;
    };
    if !m.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe") || s.eq_ignore_ascii_case("bat"))
}

fn launch_file(name: &str) -> bool {
    [
        "launch.py",
        "launch.xml",
        "launch.yaml",
        "launch.yml",
        ".launch",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

fn targets(dir: &Path, run: bool, first: bool, stop: &AtomicBool) -> Vec<String> {
    let mut values = vec![];
    if let Ok(entries) = fs::read_dir(dir) {
        for item in entries.flatten().take(4096) {
            if cancelled(stop) {
                break;
            }
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || name.chars().any(char::is_control) {
                continue;
            }
            if if run {
                executable(&item.path())
            } else {
                launch_file(&name) && item.path().is_file()
            } {
                values.push(name);
                if first {
                    break;
                }
            }
        }
    }
    values
}

pub(super) fn collect_ros2(q: &ProjectQuery, stop: &AtomicBool) -> ProviderResult {
    let mut result = ProviderResult::default();
    let Some(path) = q
        .environment
        .get("AMENT_PREFIX_PATH")
        .filter(|p| !p.is_empty())
    else {
        result
            .diagnostics
            .push("请先加载工作区的 setup 文件".into());
        return result;
    };
    let Some((verb, args)) = q.args.split_first() else {
        return result;
    };
    let run = verb == "run";
    if !run && verb != "launch" || args.len() > 1 || args.first().is_some_and(|s| !package(s)) {
        return result;
    }
    let mut seen = BTreeSet::new();
    for prefix in std::env::split_paths(path)
        .filter(|p| p.is_absolute())
        .take(256)
    {
        let index = prefix.join("share/ament_index/resource_index/packages");
        add_watch_path(&mut result, &index);
        let Ok(entries) = fs::read_dir(&index) else {
            continue;
        };
        for entry in entries.flatten().take(8192) {
            if cancelled(stop) {
                result.incomplete = true;
                return result;
            }
            let Ok(pkg) = entry.file_name().into_string() else {
                continue;
            };
            if !package(&pkg)
                || args.first().is_some_and(|p| *p != pkg)
                || !entry.path().is_file()
                || !seen.insert(pkg.clone())
            {
                continue;
            }
            // A package in an overlay shadows its namesake even when the
            // overlay has no matching target.
            let dir = if run {
                prefix.join("lib").join(&pkg)
            } else {
                prefix.join("share").join(&pkg).join("launch")
            };
            let names = targets(&dir, run, args.is_empty(), stop);
            if args.is_empty() {
                if !names.is_empty() {
                    add_values(
                        &mut result,
                        [pkg],
                        if run {
                            "含可执行程序的 ROS 2 包"
                        } else {
                            "含启动文件的 ROS 2 包"
                        },
                        "ros2.package",
                        &q.prefix,
                    );
                }
            } else {
                add_watch_path(&mut result, &dir);
                add_values(
                    &mut result,
                    names,
                    if run {
                        "ROS 2 可执行程序"
                    } else {
                        "ROS 2 启动文件"
                    },
                    if run {
                        "ros2.executable"
                    } else {
                        "ros2.launch"
                    },
                    &q.prefix,
                );
                result.incomplete = cancelled(stop);
                return result.finish();
            }
        }
    }
    result.finish()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn overlay_precedence_permissions_and_per_package_launch_files() {
        let d = tempfile::tempdir().unwrap();
        let roots = [d.path().join("overlay"), d.path().join("base")];
        for (index, root) in roots.iter().enumerate() {
            let marker = root.join("share/ament_index/resource_index/packages");
            fs::create_dir_all(&marker).unwrap();
            for name in ["demo", "empty"] {
                fs::write(marker.join(name), "").unwrap();
                let bin = root.join("lib").join(name);
                fs::create_dir_all(&bin).unwrap();
                let file = bin.join(format!("tool{index}"));
                fs::write(&file, "").unwrap();
                if name == "demo" || index == 1 {
                    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
                }
            }
            let launch = root.join("share/empty/launch");
            fs::create_dir_all(&launch).unwrap();
            fs::write(launch.join("robot.launch.py"), "").unwrap();
            fs::write(launch.join("readme.md"), "").unwrap();
        }
        let lookup = |args: &str| {
            let q = ProjectQuery {
                command: "ros2".into(),
                args: args.split_whitespace().map(str::to_string).collect(),
                environment: BTreeMap::from([(
                    "AMENT_PREFIX_PATH".into(),
                    std::env::join_paths(&roots).unwrap().into_string().unwrap(),
                )]),
                ..Default::default()
            };
            collect_ros2(&q, &AtomicBool::new(false))
                .candidates
                .into_iter()
                .map(|c| c.value)
                .collect::<Vec<_>>()
        };
        assert_eq!(lookup("run"), ["demo"]);
        assert_eq!(lookup("run demo"), ["tool0"]);
        assert_eq!(lookup("launch"), ["empty"]);
        assert_eq!(lookup("launch empty"), ["robot.launch.py"]);
        assert!(lookup("launch ../demo").is_empty());
        assert!(lookup("run empty").is_empty());
    }
}
