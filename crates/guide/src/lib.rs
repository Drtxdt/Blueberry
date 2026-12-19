//! Small offline intent vocabulary. Tags are shared by the hub, direct
//! editor and the standalone guide. No shell expansion or model calls.
use std::collections::BTreeMap;
mod presets;
pub use presets::PRESETS;

pub fn terms(id: &str) -> &'static [&'static str] {
    match id.trim_start_matches("builtin:") {
        "git-create" => &[
            "新建并切换分支",
            "创建分支",
            "新建分支",
            "xjbqhfz",
            "cjfz",
            "xjfz",
            "xinjianfenzhi",
            "xinjianbingqiehuanfenzhi",
            "create branch",
        ],
        "git-switch" => &["切换分支", "qhfz", "qiehuanfenzhi", "switch branch"],
        "git-log" => &[
            "查看提交历史",
            "查看日志",
            "ckrz",
            "cktjls",
            "chakanrizhi",
            "git log",
        ],
        "git-diff" => &["查看改动", "查看差异", "ckgd", "ckcy", "git diff"],
        "git-worktree-add" => &["创建工作树", "cjgzs", "worktree add"],
        "git-worktree-select" => &["切换工作树", "qhgzs"],
        "cargo-build" => &["编译项目", "byxm", "构建项目", "cargo build"],
        "cargo-test" => &["运行测试", "运行单元测试", "yxcs", "yxdycs", "cargo test"],
        "uv-venv" => &["创建虚拟环境", "cjxnhj"],
        "uv-sync" => &["同步依赖", "tbyl"],
        "uv-run" => &["运行 Python 脚本", "uv run"],
        "uv-pytest" => &["运行 Python 测试", "pytest"],
        "npm-run" => &[
            "运行项目脚本",
            "运行脚本",
            "yxxmjb",
            "yxjb",
            "yunxingxiangmujiaoben",
            "npm run",
        ],
        "pnpm-run" => &["运行 pnpm 脚本", "pnpm run"],
        "yarn-run" => &["运行 yarn 脚本", "yarn run"],
        "bun-run" => &["运行 bun 脚本", "bun run"],
        "compose-up" => &["启动服务", "qdfw", "启动容器", "qdrq", "docker compose up"],
        "compose-logs" => &["查看容器日志", "ckrqrz", "跟踪日志", "gzrz"],
        "ps-find" => &["查找文件", "czwj", "chazhaowenjian"],
        "codex-review" => &["审查代码", "检查代码", "scdm", "jcdm", "codex review"],
        "ps-search" => &[
            "搜索文件内容",
            "sswjnr",
            "sousuowenjianneirong",
            "search file",
        ],
        "rg-search" => &[
            "搜索项目文本",
            "ssxmwb",
            "sousuoxiangmuwenben",
            "ripgrep search",
        ],
        "ros2-run" => &[
            "运行 ROS 2 节点",
            "运行节点",
            "运行ROS2节点",
            "yxjd",
            "yxros2jd",
            "yunxingjiedian",
            "ros2 run",
        ],
        "ros2-launch" => &[
            "启动 ROS 2 应用",
            "启动ROS2应用",
            "运行启动文件",
            "yxqdwj",
            "qdros2yy",
            "yunxingqidongwenjian",
            "ros2 launch",
        ],
        "conda-run" => &[
            "在 Conda 环境运行",
            "zcondahjyx",
            "zaicondahuanjingyunxing",
            "conda run",
        ],
        "compose-exec" => &[
            "进入 Compose 服务",
            "jrcomposefw",
            "jinrucomposefuwu",
            "docker compose exec",
        ],
        "kube-exec" => &[
            "进入 Kubernetes 容器",
            "jrk8srq",
            "jinrukubernetesrongqi",
            "kubectl exec",
        ],
        other => PRESETS
            .iter()
            .find(|entry| entry.id == other)
            .map_or(&[], |entry| entry.terms),
    }
}

pub fn intent(text: &str) -> Option<&'static str> {
    // Natural language only in the live buffer: leave literal shell commands
    // to the parser, which can preserve arguments before and after the caret.
    let q = text.trim();
    if q.is_empty() || q.is_ascii() && q.contains(' ') {
        return None;
    }
    IDS.iter()
        .copied()
        .chain(PRESETS.iter().map(|item| item.id))
        .find(|id| terms(id).iter().any(|term| term.eq_ignore_ascii_case(q)))
}
const IDS: &[&str] = &[
    "git-create",
    "git-switch",
    "git-log",
    "git-diff",
    "git-worktree-add",
    "git-worktree-select",
    "cargo-build",
    "cargo-test",
    "uv-venv",
    "uv-sync",
    "uv-run",
    "uv-pytest",
    "npm-run",
    "pnpm-run",
    "yarn-run",
    "bun-run",
    "compose-up",
    "compose-logs",
    "ps-find",
    "codex-review",
    "ps-search",
    "rg-search",
    "conda-run",
    "ros2-run",
    "ros2-launch",
    "compose-exec",
    "kube-exec",
];

pub fn assignments(args: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut result = BTreeMap::new();
    for arg in args {
        let (k, v) = arg.split_once('=').ok_or("请使用 --set 字段=值")?;
        if k.is_empty()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || v.chars().any(char::is_control)
        {
            return Err("字段名无效或值包含控制字符".into());
        }
        if result.insert(k.to_owned(), v.to_owned()).is_some() {
            return Err(format!("字段 {k} 重复"));
        }
    }
    Ok(result)
}

/// Reject option injection in the builtin positional arguments. User
/// templates have their own schema and do not use this validator.
pub fn validate(id: &str, field: &str, value: &str) -> Result<(), String> {
    if !(id.starts_with("builtin:") || id.starts_with("guided:")) || value.is_empty() {
        return Ok(());
    }
    if value.chars().any(char::is_control)
        || value.trim_start().starts_with('-')
        || value.trim().is_empty()
    {
        return Err(format!(
            "字段 {field} 需要填写参数值，不能使用选项、空白或控制字符"
        ));
    }
    if field == "branch"
        && (value
            .chars()
            .any(|c| c.is_whitespace() || "~^:?*[\\".contains(c))
            || value.contains("..")
            || value.contains("@{")
            || value.ends_with('.')
            || value
                .split('/')
                .any(|s| s.is_empty() || s.starts_with('.') || s.ends_with(".lock")))
    {
        return Err("Git 分支名称无效".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_names_and_pinyin_are_unambiguous() {
        for p in PRESETS {
            for term in &p.terms[..3] {
                assert_eq!(intent(term), Some(p.id), "{term}");
            }
            assert_eq!(
                p.tokens.iter().filter(|t| t.starts_with('{')).count(),
                usize::from(p.field.is_some())
            );
        }
    }

    #[test]
    fn match_and_validate() {
        for id in IDS {
            assert_eq!(intent(terms(id)[0]), Some(*id))
        }
        assert_eq!(intent("XJBQHFZ"), Some("git-create"));
        assert!(assignments(&["a=b".into(), "a=c".into()]).is_err());
        assert!(validate("builtin:git-create", "branch", "feature/a").is_ok());
        assert!(validate("builtin:git-create", "branch", "--force").is_err());
        assert!(validate("builtin:git-create", "branch", "a..b").is_err());
    }
}
