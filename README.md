# 🫐 Blueberry

[![CI](https://github.com/Drtxdt/Blueberry/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Drtxdt/Blueberry/actions/workflows/ci.yml)
[![Beta](https://img.shields.io/badge/Windows_x64-1.0.0--beta.3-5065cc)](https://github.com/Drtxdt/Blueberry/releases/tag/v1.0.0-beta.3)
[![Stable](https://img.shields.io/github/v/release/Drtxdt/Blueberry?label=stable)](https://github.com/Drtxdt/Blueberry/releases/latest)
[![MIT](https://img.shields.io/badge/license-MIT-278475)](LICENSE)

**记得想做什么，忘了命令怎么写？** Blueberry 是用 Rust 开发的离线终端补全工具。可以边打字边看中文说明，也可以在 PowerShell 里按 <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>P</kbd>，输入“新建并切换分支”或 `xjbqhfz`，跟着向导填写分支名和起点。

填完会回到编辑行，看到 `git switch -c feature/notes main`。你可以继续改，按 <kbd>Enter</kbd> 执行，或按 <kbd>Ctrl</kbd> + <kbd>C</kbd> 取消。

[下载 Windows 1.0 Beta](https://github.com/Drtxdt/Blueberry/releases/tag/v1.0.0-beta.3) · [安装与回滚](docs/installation.md) · [配置示例](config.example.toml) · [测试结果与已知问题](docs/v1.0.0-beta.3-validation.md)

![演示 Git 子命令和分支补全，从 package.json 选择 dev，填入 HTTP 与 HTTPS 代理，以及用拼音首字母查找中文分支向导](docs/assets/blueberry-powershell.gif)

<sub>演示取自 PowerShell 7 的真实终端输出。为方便阅读，重排了菜单、缩短了等待时间，并加上按键提示。示例项目及分支仅用于演示。</sub>

## 两分钟试用

在 Windows x64 上下载 [Beta 核心 ZIP](https://github.com/Drtxdt/Blueberry/releases/download/v1.0.0-beta.3/blueberry-v1.0.0-beta.3-windows-x64.zip) 和[校验文件](https://github.com/Drtxdt/Blueberry/releases/download/v1.0.0-beta.3/blueberry-v1.0.0-beta.3-windows-x64.zip.sha256)。[核对 SHA-256](docs/installation.md#zip-安装) 后解压，在该目录的 PowerShell 里运行以下任一命令。

```powershell
.\blueberry.exe run --shell pwsh.exe        # PowerShell 7
.\blueberry.exe run --shell powershell.exe  # Windows PowerShell 5.1
```

核心包可以单独运行，无需安装 Rust、Node.js 或增强终端。输入 `exit` 返回原会话。首次试用无需修改 PowerShell 启动文件。

| 想做什么 | 在会话中试一试 |
| --- | --- |
| 换个 Git 分支 | 在仓库输入 `git sw`，按 Tab 填入 `switch`，接着看本地分支 |
| 找项目里的脚本 | 在有 `package.json` 的目录输入 `npm run `，用方向键选择脚本 |
| 找环境变量 | 输入 `$env:ht`，或在双引号里输入 `$env:pa`。只补变量名，不展示当前值 |
| 配置本地代理 | 输入 `$env:HTTP_PROXY=`，按 Tab 同时填入 HTTP 和 HTTPS 两条赋值。示例端口是 7897，执行前请按需修改 |
| 查参数用法 | 输入 `git log --`，按 F1 查看选项、示例和来源 |
| 按用途找命令 | 按 Ctrl+Alt+P 打开工作台。Beta 3 的 56 个离线向导覆盖 Git、Cargo、Python、Node、容器和 PowerShell 等任务 |

## 哪种工具更适合你

![按使用场景比较 Blueberry 的中文向导、PSReadLine 的历史预测、VS Code 的集成终端提示和 inshellisense 的跨 Shell 补全](docs/assets/completion-choices.svg)

这些能力有重叠。上图各选一种常见用法，方便从自己的工作习惯出发。

- **[PSReadLine](https://learn.microsoft.com/powershell/scripting/learn/shell/using-predictors)** 很适合复用敲过的长命令。Blueberry 的 Windows 独立会话也沿用其编辑能力。
- **[VS Code 终端 IntelliSense](https://code.visualstudio.com/docs/terminal/shell-integration#_intellisense)** 适合在编辑器里浏览路径、命令和参数。想在独立 PowerShell 窗口用中文说明和向导，可以试试 Blueberry。
- **[inshellisense](https://github.com/microsoft/inshellisense)** 是项目的灵感来源，支持多种 Shell。Blueberry 的逐键菜单优先面向 Windows PowerShell 用户。两者都受益于 [Fig 的补全规格](https://github.com/withfig/autocomplete)。

[查看详细功能差异、覆盖范围和限制](docs/blueberry-1.0.md#与同类工具的差距)

## 安装到当前用户

**1.0.0-beta.3 是预发布版。** 希望将它加入用户 PATH，可在 PowerShell 运行以下命令。脚本会验证下载的包，`-NoPrompt` 首次安装时保持自动启动关闭，升级时保留已有选择。

```powershell
$installer = (Invoke-RestMethod 'https://raw.githubusercontent.com/Drtxdt/Blueberry/v1.0.0-beta.3/install.ps1').TrimStart([char]0xFEFF)
& ([scriptblock]::Create($installer)) -Version 1.0.0-beta.3 -NoPrompt
```

重新打开终端，输入 `blueberry` 开始。当前稳定版为 [v0.5.3](https://github.com/Drtxdt/Blueberry/releases/tag/v0.5.3)，已于 2026-10-26 发布。省略 `-Version 1.0.0-beta.3` 会优先安装稳定版。

| 平台 | 体验 |
| --- | --- |
| Windows x64，PowerShell 7 + PSReadLine 2.4.5 | 推荐试用，支持逐键菜单、详情和表单 |
| Windows x64，Windows PowerShell 5.1 + PSReadLine 2.0.0 / 2.4.5 | 支持逐键菜单。独立入口启动和 Cargo 长输入仍有延迟 |
| 其他 PSReadLine 版本 | 可以手动调出补全，保留原生编辑和已有快捷键 |
| Linux / macOS | 源码预览，Bash、Zsh、Fish、pwsh 使用各自的补全接口 |
| CMD / Nushell / Xonsh | 实验接口 |

Beta 核心包未签名。正式版的性能和实机验收仍在进行。[本轮记录](docs/v1.0.0-beta.3-validation.md) 列出了启动、首项延迟、空闲 CPU 与中文输入法的验证边界。

### 快捷键

| 按键 | 动作 |
| --- | --- |
| Ctrl+Space · ↑ / ↓ · Tab | 打开补全、选择、填入 |
| Esc · F1 · PageUp / PageDown | 关闭菜单、切换详情、翻页 |
| Ctrl+Alt+P · Ctrl+Alt+F | 打开工作台、按用途搜索 |
| Ctrl+Alt+Space | 请求当前 PowerShell 的原生补全 |
| Ctrl+Alt+C · Ctrl+Alt+R | 刷新命令索引、重载配置 |
| Ctrl+Alt+D | 手动读取当前工具的资源候选 |

### 跨终端候选版 Blueberry Next

[独立试用和按键说明](docs/blueberry-next.md) · [与 PSCompletions 的 Bash、Zsh、Fish 同题实测](docs/validation/bash-paired.md)

在 WSL 或 Linux 用源码构建后，运行 `./target/release/blueberry run --shell zsh --integration enhanced`。把 `zsh` 换成 `bash` 或 `fish` 也可以。**F6** 打开菜单，**F7** 打开工作台，原生 Tab 继续可用。PowerShell 在菜单中按 **Ctrl+F** 筛选。候选版与上方发布的 Beta 3 分开安装。

### 开发分支里的命令助手

已经写好一条长命令，只想改端口？输入 `docker run -p 8080:80 --name web nginx`，按 **Ctrl+Alt+P**，选择 **编辑当前命令 → 主机端口**。输入 `3000` 后，预览里只会改动主机端口。确认后命令留在编辑行，仍可撤销。

![开发版实测，选中主机端口并保留其他字段](docs/assets/command-fields.png)

| 想做的事 | 在工作台试试 |
| --- | --- |
| 看懂 `cargo test --release -p` 缺了什么 | 选“解释当前命令”，查看缺失的工作区包与示例 |
| 根据报错找下一步 | 输入 `xf`，粘贴一行已脱敏的报错。Tab 只填回建议，Esc 忽略 |
| 从指定分支开始开发 | 搜索“从 main 开个新分支”，确认新分支名和预填起点 |
| 在 VS Code 里只用手动触发 | 在开发版设置按 Ctrl+4，再按 Ctrl+S 保存 |

上述功能可与 Beta 3 并行试用。[本机启动与中文使用指南](docs/command-intelligence.md) · [English guide](docs/command-intelligence.en.md) · [编写补全规格](docs/spec-sdk.md) · [本轮回归和性能](docs/validation/command-intelligence.md)

### 在开发版中试用参数下拉菜单

从当前分支构建后，运行仓库里的可执行文件。上面的 Beta 3 下载包仍使用旧表单。

```powershell
cargo build --release --locked --bin blueberry
.\target\release\blueberry.exe run --shell pwsh.exe
```

在有多个分支的 Git 仓库里按 **Ctrl+Alt+P**，输入 `qhfz`，选中“切换 Git 分支”后按 Enter。标题会显示字段名、当前步骤和是否必填。每个分支独占一行，`›` 标出当前选择，右侧同步预览命令。窄窗口把预览移到列表下方。

![开发版 PowerShell 参数菜单，左侧选中 feature/search，右侧预览 git switch feature/search](docs/assets/blueberry-parameters.png)

| 操作 | 在参数表单中的作用 |
| --- | --- |
| ↑ / ↓、PageUp / PageDown | 选择或翻页。直接键入文字可筛选候选 |
| Tab | 补全当前值，留在这一项。手动输入的文本可以用 Enter 原样确认 |
| Enter、Shift+Tab | 确认当前参数、回到上一个参数。选中“跳过此项”可以留空 |
| Esc、Ctrl+C | 取消填写，保留原命令行 |

最后一次确认只把命令填回编辑器。检查无误后再按 Enter 执行。还可以试试 `yxxmjb` 选择 npm 脚本，`sswjnr` 搜索文件内容，或 `ssxmwb` 搜索项目文本。

### 配置和隐私

- `blueberry config edit` 打开中文设置页，`blueberry tools` 管理工具，`blueberry doctor` 诊断键位冲突、编辑器和终端连接。配置文件位于 `%APPDATA%\Blueberry\config.toml`。
- 需要自动启动时运行 `blueberry startup enable`。这会管理当前用户的 PowerShell profile 和编辑器模块。用 `blueberry startup status` 查看，`blueberry startup disable` 关闭。
- Blueberry 的项目历史记录默认关闭。环境变量建议可以从 PowerShell 历史提取名称，名称本身也可能包含项目信息。设置 `history.private = true` 或 `BLUEBERRY_NO_HISTORY=1` 可关闭历史来源。[环境变量与隐私边界](docs/blueberry-1.0.md#环境变量补全)
- 本地命令规格、中文向导和项目脚本可离线使用。远程资源查询以及可能执行项目代码的 Gradle、Ansible 等操作需要手动触发。[补全数据与工具管理](docs/blueberry-1.0.md)

<details>
<summary>更多用法、扩展规格与增强终端</summary>

```powershell
blueberry guide xjbqhfz --set branch=feature/notes --set base=main
blueberry guide 运行项目脚本 --json --choices
blueberry complete --line 'cargo b' --explain
blueberry specs list
blueberry migrate --check
```

开发版提供 80 个离线向导，内置中文规格覆盖 100 个根命令、787 个上下文。Beta 3 覆盖 73 个根命令、756 个上下文。[离线扩展索引](specs/fig/coverage.json)另含 708 个根命令、49,465 个上下文，两者有重叠。只导入可静态读取的声明，运行时不执行 Fig 的 JavaScript 生成器。可用[个人 TOML 规格](docs/specifications.md)补充命令和说明。

官方 Windows Terminal 可用 `blueberry terminal-profile --install --shell pwsh.exe` 注册专用入口。可选增强组件独立下载，提供原位菜单覆层和历史属性恢复。安装、升级及回滚见[安装指南](docs/installation.md)。

</details>

<details>
<summary>从源码构建与测试</summary>

需要 Rust 1.94 或更高版本。首次在 Windows 构建还需要 PowerShell 7、Git、Python 3 和 curl。准备脚本会在 `target` 下下载固定版本的 .NET SDK、PSReadLine 和 ConPTY。

```powershell
pwsh -NoProfile -File ./scripts/bootstrap-windows.ps1
cargo build --release --locked
.\target\release\blueberry.exe run --shell pwsh.exe
```

Linux 或 macOS 可按下面的方式试用预览版。

```bash
cargo build --release --locked
./target/release/blueberry run --shell zsh
```

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --lib --test blueberry --test engine --test providers --test completion_quality
python -B -m unittest discover -s tests -p 'test_*.py'
```

更多细节见 [1.0 验收说明](docs/qualification-1.0.md)、[实机检查表](docs/installation.md#本机验收)和[发布流程](docs/releasing.md)。

</details>

## 许可

Blueberry 使用 [MIT](LICENSE) 许可。第三方依赖和数据的许可原文见 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt)。
