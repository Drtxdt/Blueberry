# Blueberry

[![CI](https://github.com/Drtxdt/Blueberry/actions/workflows/ci.yml/badge.svg)](https://github.com/Drtxdt/Blueberry/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Drtxdt/Blueberry?include_prereleases)](https://github.com/Drtxdt/Blueberry/releases)

Blueberry 是用 Rust 编写的离线终端补全工具，灵感来自 [microsoft/inshellisense](https://github.com/microsoft/inshellisense)。输入命令看参数、路径和说明，也可以用中文找到要做的事，逐项填写后再决定是否执行。

当前源码为 **1.0.0-beta.3**，尚未公开发布。Linux 和 macOS 保持预览。Windows x64 的独立 PowerShell 会话提供逐键菜单，保留 Windows PowerShell 5.1 和 PowerShell 7 的私有编辑器与嵌套兼容模式。Bash、Zsh、Fish 和跨平台 pwsh 通过 Shell 自身的补全接口工作。Nushell、Xonsh 和 CMD 接口仍在试验。

[1.0 验收说明](docs/qualification-1.0.md) · [功能对比、覆盖范围与验证记录](docs/blueberry-1.0.md) · [配置示例](config.example.toml) · [原有版本的复审记录](docs/review-round2.md)

## 试用 Windows 1.0 Beta

校验测试包的 SHA-256 后解压到新目录，在该目录打开 PowerShell。用下面任一命令进入独立会话。输入 `exit` 可以退出。自动启动需要另行开启。

```powershell
.\blueberry.exe run --shell powershell.exe
.\blueberry.exe run --shell pwsh.exe
```

输入 `$env:ht` 可以查看代理变量名。输入 `$env:HTTP_PROXY=` 再按 Tab 可填入本地双代理模板。按 Ctrl+C 可取消当前输入。详情见[环境变量补全](docs/blueberry-1.0.md#环境变量补全)。

## 试用当前源码

需要 Rust 1.94 或更新版本。Windows x64 还需要 PowerShell 7、Git、Python 3 和 curl。首次 Windows 构建会在 `target` 下准备已固定版本的 .NET SDK、PSReadLine 与 ConPTY。已有 SDK 时可传 `-Dotnet` 指定路径。

```powershell
# Windows x64，在仓库根目录执行
pwsh -NoProfile -File ./scripts/bootstrap-windows.ps1
cargo build --release --locked
.\target\release\blueberry.exe run --shell pwsh
```

```bash
# Linux 或 macOS，使用已安装的 Shell
cargo build --release --locked
./target/release/blueberry run --shell zsh
```

构建时直接使用仓库内的声明式规格。运行无需 Node.js。运行和 `init` 都不会改写用户的启动文件。下文用 `blueberry` 代表生成的程序。

```powershell
blueberry guide 撤销上一次提交但保留修改 --json
blueberry guide 新建并切换分支 --set branch=feature/demo --set base=main
blueberry guide 运行项目脚本 --json --choices
blueberry complete --line 'sudo git log --one' --shell bash --json
blueberry complete --line 'aws s3 ' --explain
blueberry init --shell fish
blueberry migrate --check
```

56 个内置向导均可离线使用。在独立会话里按 **Ctrl+Alt+P**，输入 `xjbqhfz` 或“新建并切换分支”。按提示填写，确认后只填回编辑行。原有收藏、项目授权、个人规格和模板仍在原目录。执行 `migrate --apply` 时才备份并升级配置，`migrate --rollback` 可恢复未被再次编辑的配置。

## 安装已发布的版本

按仓库归档的发布回执，当前公开版本为 [v0.5.3](https://github.com/Drtxdt/Blueberry/releases/tag/v0.5.3)，已于 2026-10-26 发布。

以下脚本下载 GitHub 上已发布的版本。要试用上述开发版，请使用源码构建步骤。

```powershell
(irm 'https://raw.githubusercontent.com/Drtxdt/Blueberry/main/install.ps1').TrimStart([char]0xFEFF) | iex
```

安装脚本下载 GitHub Release，校验文件后安装到当前用户目录，并询问是否随 PowerShell 启动。默认选择最新稳定版；只有 Beta 版本时安装最新公开 Beta。

也可以从 [Releases](https://github.com/Drtxdt/Blueberry/releases) 下载 Windows x64 ZIP，解压后运行 `blueberry.exe`。指定版本、升级、回滚和卸载步骤见 [安装指南](docs/installation.md)。

0.5.3 默认安装核心包，不下载 Terminal。推荐使用 `blueberry terminal-profile --install --shell pwsh.exe` 在官方 Windows Terminal 注册专用入口。修改版 Terminal 作为可选增强包，通过 `blueberry terminal install --package <增强包.zip>` 安装，再由 `blueberry-terminal` 启动；组件独立升级、回滚和卸载，核心升级保留组件设置。这些管理入口已随 0.5.3 发布。

| 运行环境 | 菜单与编辑行为 |
| --- | --- |
| 官方 Windows Terminal、VS Code 等普通终端 | 输入行下方预留菜单区域，必要时滚动，只清理菜单自己的内容 |
| 已连接增强接口的修改版 Terminal | 原位置覆层，由终端保存并恢复完整历史属性 |
| 增强组件已安装但当前连接不可用 | 使用普通终端模式，`doctor --json` 报告实际连接和降级原因 |
| 未匹配的 PSReadLine | 手动打开补全、用途搜索和工作台，保留原生编辑、历史和用户键位 |

组件安装和编译支持不代表当前会话已连接增强接口。最终包的实际能力与人工验收状态见[候选验收记录](docs/v0.5.3-validation.md)。

## 快速开始

在你的终端中输入：

```powershell
blueberry
```

进入会话后，试着输入你常用的命令，例如：

```powershell
git log --
codex exec --
uv python
Get-ChildItem .\
```

菜单出现后，用方向键选择，按 **Tab** 接受，按 **Esc** 关闭，按 **F1** 阅读详情。

自动启动可以随时调整：

```powershell
blueberry startup enable
blueberry startup disable
blueberry startup status
```

## 菜单和隐私

默认有输入时会显示候选、参数要求、等待或无匹配状态，空行收起，Esc 暂时关闭。宽屏会在候选旁显示当前项的说明。`blueberry config edit` 可选择到达边界后循环、停住或退出菜单。

新项目历史默认关闭。启用 `[history] record = true` 后，独立 direct 会话会在本机记录命令正文、目录、会话和执行结果。`blueberry history --scope project --success` 可查看当前项目的成功命令。过滤规则无法识别所有敏感信息。需要隐私时设置 `private = true`，或在启动前设置 `BLUEBERRY_NO_HISTORY=1`。详见[历史保留与隐私边界](docs/blueberry-1.0.md#运行诊断与隐私)。

## 功能与示例

| 功能 | 用法 |
|---|---|
| 环境变量 | PowerShell 输入 `$` 或 `$env:` 可选变量名。`$env:HTTP_PROXY=` 可补全一对本地代理赋值，Tab 只填入。见[示例和隐私说明](docs/blueberry-1.0.md#环境变量补全) |
| 命令与参数补全 | 按当前子命令和已输入参数筛选候选，支持明确的枚举值和目录参数 |
| 中文说明 | 内置说明优先使用中文，本机帮助提供英文兜底；用户可自行覆盖 |
| 本机帮助学习 | 对已登记且入口可信的工具按需获取帮助，缓存绑定实际安装入口和文件指纹 |
| 参数引导 | `codex --model` 等待模型值时显示参数格式，提示文字不会被插入 |
| 用途搜索 | 输入“查看分支”，按 Ctrl+Alt+F 搜索；在命令后搜索时限定当前上下文 |
| 详情页 | F1 查看说明、参数格式、示例和来源，长内容可翻页 |
| 原生补全 | Ctrl+Alt+Space 手动调用当前 PowerShell 会话的补全 |
| 图标与主题 | Unicode / Nerd Font 图标，支持深色、浅色及高对比度主题 |
| 命令工作台 | Ctrl+Alt+P 搜索收藏、结构化模板、当前会话历史、项目操作和 Blueberry 管理入口 |
| 常用命令建议 | 输入完整命令前缀时，在普通菜单中补充收藏、项目操作和最近历史 |

内置规则涵盖 PowerShell、Git/GitHub、Rust、Python、Conda、前端工具、Go、.NET、CMake、容器与集群工具、SSH、Codex 和 winget。本轮还加入 Deno、Java/Maven/Gradle、Make/Ninja/Just/Task、Terraform/OpenTofu、Ansible、常用 Windows 命令、AWS/Azure/Google Cloud CLI，以及 PostgreSQL、MySQL、SQLite、Redis 和 MongoDB 客户端。项目补全可读取脚本、依赖、环境、工作区、构建目标、基础设施变量、Compose 服务、Kubernetes 上下文和 SSH Host。

本机项目、环境、云配置名称和数据库连接配置自动更新。远程 Docker、Kubernetes、Helm、云资源和数据库对象使用 **Ctrl+Alt+D** 主动读取。Gradle 任务查询和 Ansible 插件解析等可能执行项目代码的操作也只允许手动刷新。

### 补全知识从哪里来

原生规格有 73 个根命令和 756 个上下文。离线扩展索引另含 708 个根命令、49,465 个上下文，两者有重叠。详见[转换报告](specs/fig/coverage.json)。扩展只包含可静态读取的声明和少量手工规则，JavaScript 生成器不会随命令执行。

Blueberry 将几类知识合并后生成菜单：用户 TOML 规格与说明覆盖拥有最高优先级；内置规格提供稳定的中文命令、参数、格式和示例；本机程序帮助补充当前安装版本及插件命令；项目和本机动态提供器读取脚本、环境、目标和资源；PowerShell 原生补全的有效 ToolTip 可作为当前会话说明。

本机帮助按工具登记固定调用方式。Cargo 根命令分别读取 `cargo --list` 和 `cargo --help`，Git、pnpm、Docker 等使用各自适配器。只有帮助适配器和解析器都确认命令段或选项段完整时，Blueberry 才会隐藏本机版本不存在的内置项目；输出截断、格式未知或标题缺失时只追加知识。别名会指向规范命令，例如 `cargo b` 使用 `cargo build` 的规则。

学习缓存绑定实际程序入口、文件指纹、帮助适配器和解析器版本。升级程序或解析器后缓存会自动失效。以下命令可以查看每个候选的来源、学习状态、动态提供器和隐藏依据：

```powershell
blueberry complete --line "cargo b" --explain
blueberry specs list
blueberry doctor --json
blueberry tools
```

未知工具可以手动学习：

```powershell
blueberry specs learn mytool
blueberry specs list
blueberry specs forget mytool
```

学习在本机完成，后台任务有超时和输出大小限制。更复杂的参数关系可通过 [TOML 规格](docs/specifications.md) 补充。

## 快捷键

| 按键 | 操作 |
|---|---|
| Ctrl+Space | 打开补全菜单 |
| Tab | 接受选中候选 |
| ↑ / ↓ | 移动菜单选项 |
| Esc | 关闭菜单或退出用途搜索 |
| F1 | 打开或关闭详情 |
| PageUp / PageDown | 翻页 |
| Ctrl+Alt+F | 按用途搜索当前编辑词 |
| Ctrl+Alt+Space | 请求 PowerShell 原生补全 |
| Ctrl+Alt+C | 刷新命令索引 |
| Ctrl+Alt+R | 重载配置 |
| Ctrl+Alt+D | 刷新当前工具的资源候选 |
| Ctrl+Alt+P | 打开收藏、模板和历史工作台 |

Enter 保持 PowerShell 的执行行为。快捷键发生冲突时，可运行 `blueberry doctor` 查看诊断并修改配置。

## 配置

默认配置为 `%APPDATA%\Blueberry\config.toml`，安装目录为 `%LOCALAPPDATA%\Blueberry\bin`，缓存为 `%LOCALAPPDATA%\Blueberry\cache`。

```powershell
blueberry config edit
blueberry config init
blueberry config check
blueberry theme
blueberry doctor
blueberry doctor --json
blueberry tools
blueberry setup
blueberry hub
```

`blueberry config edit` 打开中文设置页，可调整外观、补全、快捷键、资源和学习开关。方向键或 Tab 选择，Enter 修改，`/` 搜索，Ctrl+M 只看修改项，Ctrl+1／2／3 应用默认、精简或手动触发预设，Ctrl+D 查看差异，Ctrl+S 保存。修改外观时可以预览效果。

`blueberry tools` 打开可搜索的工具管理页，可查看入口、规则、动态能力和帮助学习状态，并按工具调整帮助及动态候选。`blueberry setup` 使用分步页面选择图标、补全方式和自动启动。
工具页中的普通字符只用于搜索；F2 学习帮助、F3 查询版本、F4 切换帮助、F5 切换动态候选、Ctrl+Delete 清除学习缓存。保存失败时显示错误并保留原开关状态。
引导第一页可实际按下补全、用途搜索和工作台快捷键；页面只标记终端送达的组合键，未点亮时可在设置中改键。

`blueberry hub` 汇总收藏、模板、当前 PowerShell 会话历史、准确的 PSReadLine 历史文件和项目操作。会话中按 Ctrl+Alt+P 后直接输入关键词，Enter 将命令填回但不会执行，Tab 或 F1 查看预览，Esc 保留原编辑行。独立运行时，确认后的命令复制到剪贴板。详细格式见 [命令工作台](docs/workbench.md)。

工作台可从已输入的 `git switch -c`、`cargo test -p/--features/--test` 和 `docker compose up/logs` 打开参数表单。选择“继续填写”后输入或选择参数，确认只填回当前行。仓库根目录的 `.blueberry/commands.toml` 可声明项目命令包；先用 `blueberry packs review` 查看来源和变化，再用 `blueberry packs approve <SHA-256>` 批准。文件变化会立即停用包；`blueberry packs list/revoke` 可查看或撤销。格式见 [命令工作台](docs/workbench.md)。

```powershell
blueberry hub --add "启动开发服务" --command "npm run dev"
blueberry hub --remove "启动开发服务"
```

设置页保留 TOML 注释和高级配置。需要编辑自定义颜色、规格目录或命令说明时，选择“打开 TOML”。独立配置使用 `blueberry --config .\my-config.toml config edit`。Nerd Font 图标需要终端已配置相应字体。

工具页、设置页和 setup 共用配置写入锁及原子替换。设置页保存字段差异，合并其他会话对不同字段的修改；同一字段冲突时报告错误并保留待编辑内容。表单中可按 Shift+Tab 返回上一字段，修改前置参数后会重新请求相关候选。

可用 `blueberry terminal-profile --install --shell pwsh.exe` 注册官方 Windows Terminal 的专用启动入口；`--status` 查看，`--remove` 移除。无参数仍打印配置。入口使用微软的 [JSON fragment 扩展](https://learn.microsoft.com/en-us/windows/terminal/json-fragment-extensions)，不修改 Terminal 的 `settings.json`、默认终端或 PowerShell profile。

普通命令行编辑期间，右键粘贴和文字选择沿用 Windows Terminal 的设置。多行右键粘贴会作为一次 PSReadLine 编辑插入，管道首行、空行、中文和光标右侧内容都会保留；外部程序请求鼠标输入时，Blueberry 将鼠标操作转交给该程序。

安装时使用兼容性较好的 Unicode 图标。终端已配置 Nerd Font 时，可修改：

```toml
[ui]
icons = true
icon_style = "nerd"
```

工作台和按工具覆盖示例：

```toml
[workbench]
history_limit = 2000
suggestions = true
suggestion_limit = 6

[tools.docker]
dynamic = true
help = true
resources = "manual"
```

[什么是Nerd Font?](https://www.nerdfonts.com/)

完整选项见 [配置示例](config.example.toml)。使用独立配置或指定 PowerShell：

```powershell
blueberry --config .\my-config.toml
blueberry run --shell powershell.exe
blueberry run --shell pwsh.exe
```

## 开发与测试

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --lib --test blueberry --test engine --test providers --test specs
cargo run --release --locked --example completion_latency
```

Windows 首次运行前请完成上面的依赖准备。热路径基准只测进程内计算与生成菜单的时间。真实启动、终端绘制、输入法、缩放和长期稳定性按[验证说明](docs/blueberry-1.0.md#架构与验证边界)和[本机检查表](docs/installation.md#本机验收)分别检查。公开发布仍需走[发布流程](docs/releasing.md)。

## 许可证

[MIT](LICENSE)。依赖许可证见 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt)。
