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

// rosidl_interfaces is a line-oriented index. Read only its relative file
// names. No interface definition, Python module or launch file is imported.
fn interface_names(marker: &Path, pkg: &str, kind: &str) -> Vec<String> {
    let Ok(meta) = marker.metadata() else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return Vec::new();
    }
    let Ok(contents) = fs::read_to_string(marker) else {
        return Vec::new();
    };
    contents
        .lines()
        .filter_map(|line| {
            let (dir, file) = line.split_once('/')?;
            let (name, ext) = file.rsplit_once('.')?;
            (matches!(dir, "msg" | "srv" | "action")
                && (dir == ext || ext == "idl")
                && (kind.is_empty() || kind == dir)
                && name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                && name
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_'))
            .then(|| format!("{pkg}/{dir}/{name}"))
        })
        .collect()
}

/// Return None while the user is entering an option value, or if the
/// remaining arguments are ambiguous. A graph probe must never replace
/// the argument of --qos-reliability, --field, --rate, etc.
pub(crate) fn positional_count(args: &[String]) -> Option<usize> {
    let mut args = args.iter();
    let mut count = 0;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--" => return Some(count + args.len()),
            "--once"
            | "--no-daemon"
            | "--use-sim-time"
            | "--verbose"
            | "-v"
            | "--include-hidden"
            | "--include-hidden-nodes"
            | "--all"
            | "--feedback"
            | "--raw"
            | "--csv"
            | "--full-length"
            | "--no-arr"
            | "--no-str"
            | "--wall-time" => {}
            "--rate" | "-r" | "--times" | "--qos-profile" | "--qos-depth" | "--qos-history"
            | "--qos-reliability" | "--qos-durability" | "--field" | "--spin-time"
            | "--timeout" | "--window" | "--truncate-length" | "--keep-alive" | "--node-name" => {
                args.next()?;
            }
            value if value.starts_with("--") && value.contains('=') => {}
            value if value.starts_with('-') => return None,
            _ => count += 1,
        }
    }
    Some(count)
}

fn value_index(q: &ProjectQuery, path: &str, stop: &AtomicBool) -> ProviderResult {
    let mut out = ProviderResult::default();
    let [group, verb, rest @ ..] = &q.args[..] else {
        return out;
    };
    let Some(slot) = positional_count(rest) else {
        return out;
    };
    let (resource, kind) = match (group.as_str(), verb.as_str(), slot) {
        ("pkg", "prefix" | "xml" | "executables", 0) => ("packages", None),
        ("interface", "package", 0) => ("rosidl_interfaces", None),
        ("interface", "show" | "proto", 0) => ("rosidl_interfaces", Some("")),
        ("topic", "echo" | "pub", 1) | ("topic", "find", 0) => ("rosidl_interfaces", Some("msg")),
        ("service", "call", 1) | ("service", "find", 0) => ("rosidl_interfaces", Some("srv")),
        ("action", "send_goal", 1) => ("rosidl_interfaces", Some("action")),
        _ => return out,
    };
    let mut seen = BTreeSet::new();
    for root in std::env::split_paths(path)
        .filter(|p| p.is_absolute())
        .take(256)
    {
        let dir = root.join("share/ament_index/resource_index").join(resource);
        add_watch_path(&mut out, &dir);
        let Ok(files) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in files.flatten().take(8192) {
            if cancelled(stop) || out.candidates.len() >= 16384 {
                out.incomplete = true;
                return out.finish();
            }
            let Ok(pkg) = entry.file_name().into_string() else {
                continue;
            };
            if !package(&pkg) || !entry.path().is_file() || !seen.insert(pkg.clone()) {
                continue;
            }
            if let Some(kind) = kind {
                add_values(
                    &mut out,
                    interface_names(&entry.path(), &pkg, kind),
                    "ROS 2 接口类型",
                    "ros2.interface",
                    &q.prefix,
                );
            } else {
                add_values(
                    &mut out,
                    [pkg],
                    "已安装的 ROS 2 包",
                    "ros2.package",
                    &q.prefix,
                );
            }
        }
    }
    out.finish()
}

pub(super) fn collect_ros2(q: &ProjectQuery, stop: &AtomicBool) -> ProviderResult {
    matching(q, stop, |pkg| prefix_matches(pkg, &q.prefix))
}

pub(super) fn matching(
    q: &ProjectQuery,
    stop: &AtomicBool,
    matches: impl Fn(&str) -> bool,
) -> ProviderResult {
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
    if !run && verb != "launch" {
        return value_index(q, path, stop);
    }
    let mut args = args;
    while let Some(option) = args.first().filter(|s| s.starts_with('-')) {
        let n = match (run, option.as_str()) {
            (true, "--prefix") | (false, "--launch-prefix" | "--launch-prefix-filter") => 2,
            (
                false,
                "-s"
                | "-d"
                | "-n"
                | "-p"
                | "-a"
                | "--show-args"
                | "--show-arguments"
                | "--debug"
                | "--print"
                | "--noninteractive"
                | "--print-description"
                | "--show-all-subprocesses-output",
            ) => 1,
            _ => return result,
        };
        let Some(next) = args.get(n..) else {
            return result;
        };
        args = next;
    }
    if args.len() > 1 || args.first().is_some_and(|s| !package(s)) {
        return result;
    }
    let mut seen = BTreeSet::new();
    for prefix in std::env::split_paths(path)
        .filter(|p| p.is_absolute())
        .take(256)
    {
        let index = prefix.join("share/ament_index/resource_index/packages");
        add_watch_path(&mut result, &index);
        if let Some(pkg) = args.first() {
            if !index.join(pkg).is_file() {
                continue;
            }
            // Resolve a named package directly. The first marker shadows
            // identical packages in every lower-priority workspace.
            let dir = if run {
                prefix.join("lib").join(pkg)
            } else {
                prefix.join("share").join(pkg).join("launch")
            };
            add_watch_path(&mut result, &dir);
            add_values(
                &mut result,
                targets(&dir, run, false, stop),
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
            if !matches(&pkg)
                || !package(&pkg)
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
            if !targets(&dir, run, true, stop).is_empty() {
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
        assert_eq!(lookup("launch --show-args empty"), ["robot.launch.py"]);
        assert_eq!(lookup("run --prefix gdb demo"), ["tool0"]);
        assert_eq!(lookup("pkg prefix"), ["demo", "empty"]);
        for (i, root) in roots.iter().enumerate() {
            let dir = root.join("share/ament_index/resource_index/rosidl_interfaces");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("demo"), format!("msg/Test{i}.idl\nmsg/Test{i}.msg\nsrv/Add.srv\naction/Walk.action\nmsg/../Test.idl\nmsg/Bad;cmd.idl\n")).unwrap();
        }
        assert_eq!(lookup("interface package"), ["demo"]);
        assert_eq!(
            lookup("interface show"),
            ["demo/action/Walk", "demo/msg/Test0", "demo/srv/Add"]
        );
        assert_eq!(lookup("topic pub /output"), ["demo/msg/Test0"]);
        assert_eq!(lookup("topic pub --rate 2 /output"), ["demo/msg/Test0"]);
        assert!(lookup("topic pub /output --rate").is_empty());
        assert_eq!(lookup("topic find"), ["demo/msg/Test0"]);
        assert_eq!(lookup("service call /compute"), ["demo/srv/Add"]);
        assert_eq!(lookup("action send_goal /task"), ["demo/action/Walk"]);
        assert!(lookup("topic pub /output demo/msg/Test0").is_empty());
    }
}
