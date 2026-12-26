# 编写本地补全规格

Blueberry 读取 UTF-8 TOML。请在[开发版会话](command-intelligence.md)里使用临时别名 `blueberry-dev`，避免把测试规格安装到其他版本。创建和安装都拒绝覆盖同名文件。

```powershell
blueberry-dev specs init my-cli
blueberry-dev specs validate .\my-cli.toml
blueberry-dev specs test .\my-cli.toml
blueberry-dev specs install .\my-cli.toml
blueberry-dev specs check
blueberry-dev specs list
```

## 从一个文件开始

[脚本名示例](../examples/specs/my-cli.toml) 声明一个命令，把当前目录的 package.json 中 scripts 的键名作为候选。键对应的脚本内容不会显示或执行。将 [JSON Schema](../examples/specs/schema.json) 关联到编辑器的 TOML 校验器。最终以 CLI 校验为准，它还会检查引用关系和来源白名单。

每个 `[[nodes]]` 的 `path` 是空格分隔的命令上下文。新上下文需要中文说明。节点上的 `provider` 补位置参数，`[[nodes.options]]` 上的 `provider` 配合 `value_kind = "text"` 补选项值。指定选项列表时将替换原列表。请在空配置目录里先测试覆盖效果。

[多来源示例](../examples/specs/dev-tools.toml) 包含 nr 脚本、uv run 的 Python 入口、cargo hack 特性、rustfmt 文件和内置 Git 分支。按需复制其中的节点和相应来源即可。文件内必须声明用到的 local 名称，安装目录中的名称不可重复。

| kind | 必填字段 | 输出 |
|---|---|---|
| json | path、key | 指定对象的键名 |
| toml | path、key | 指定表的键名 |
| directory | path | 目录下一级文件或目录的项目相对路径，可用 extension 筛选 |
| builtin | builtin | 审核过的固定 Rust 提供器，允许值见 Schema |

## 边界与测试

- 相对路径从当前工作目录开始，用 / 分隔，最多 10 段。拒绝绝对路径、父目录、网络地址、符号链接和 Windows 重解析点。key 用点号分隔，最多 8 层。请在本地磁盘的项目目录内使用。
- 文件读取上限为 256 KiB。目录最多检查 512 项，每次最多返回 128 行，每项最多 256 字节。解析缓存按数据源与文件内容摘要匹配，最多保留 16 份键名快照。取消和 40 ms 协作预算在读取和解析的边界检查，不能强制中断操作系统正在执行的 I/O。内置来源沿用各自的执行预算。
- 单个规格最多 2 MiB、64 个来源、100 个测试。每个 `[[tests]]` 在新临时目录里创建 files，输入 line，检查 expect 列出的每个候选。测试不会执行输入行。普通路径扫描和未声明的项目来源在用例中停用。不要在夹具中放入密钥或真实用户数据。
- 不接受 shell、JavaScript、Lua、网络请求或自定义可执行文件。缺失或无效数据在菜单中降级为诊断。提交规格前请验证空文件、错别字、空格路径和来源缺失的情况。

[Fig 动态场景迁移清单](fig-dynamic.md) 由 `python scripts/report-fig-dynamic.py` 从仓库快照生成。该清单记录可复用的场景和待办。

## English quick start

Run the six commands at the top in a disposable directory inside the [development session](command-intelligence.en.md). Use the full path to the new executable outside that session. Edit the generated TOML and add a fixture for each new source. Use `specs validate` for grammar and reference checks, then `specs test` to assert completion labels in isolated directories. Install only after checking the changes to existing nodes. A new session picks up installed specs.

The [working examples](../examples/specs/dev-tools.toml) show JSON object keys, TOML table keys, directory entries and audited providers. Paths are relative to the current project directory. Use forward slashes. Shell code, custom executables, links and network paths are disallowed. Keep fixtures small, local and free of secrets. The [schema](../examples/specs/schema.json) lists fields and built-in provider IDs.
