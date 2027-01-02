# Blueberry Next 跨终端候选版

[English](../README.en.md) · [中英文演示与同题对照](validation/next.md) · [补全包说明](spec-sdk.md)

这个分支保留 Beta 3 的下载和升级路径。Next 是单独构建的日用候选版。它随会话启动，退出后结束，无需修改 PATH、默认终端或 Shell 启动脚本。源码初装脚本只接受未使用的目标目录。Linux 用户也可以用[通用包安装和回退](linux-package.md)，它保留旧的源码版 Next。

## Windows x64

使用 Rust 1.94 或更高版本、Git、Python 3 和 PowerShell 7。在仓库根目录运行下列命令。第一步会通过网络准备私有 .NET SDK、PSReadLine 和 ConPTY，文件位于工作区的 `target` 目录中。

```powershell
pwsh -NoProfile -File ./scripts/bootstrap-windows.ps1
cargo build --release --locked --bin blueberry
.\scripts\prepare-development.ps1 -Channel Next
$next = "$env:LOCALAPPDATA\Blueberry-Next"
& "$next\Blueberry-Next.cmd" --shell pwsh.exe
# 也可单独启动 5.1
& "$next\Blueberry-Next.cmd" --shell powershell.exe
```

已安装时直接打开 `Blueberry-Next.cmd`。在 PowerShell 里输入 `git sw`，按 Tab 填回。普通编辑行的 Enter 仍由 PSReadLine 处理。按 Ctrl+F 进入独立筛选，Ctrl+T 标记可多选项。在工作台、筛选或参数表单里确认只修改编辑行。按 Ctrl+Alt+P 可以编辑、解释当前命令，或搜索中文向导。F1 打开详情，Esc 取消。原生 PSReadLine 会话保留终端的鼠标文本选择。

在 Ctrl+F 筛选中，← / → 移动搜索光标，Ctrl+U 清空，Shift+Tab 返回完整列表。普通编辑行用 Tab 连续填入子命令和选项。对照实测中会隔离历史和测试配置，日用时仍保留个人 Shell 配置。

### 如果中断外部程序后 PowerShell 退出

先回到原终端检查退出码和上一会话的状态。不要重复执行可能已经生效的命令。

```powershell
& "$next\blueberry-next.exe" doctor --json |
    ConvertFrom-Json | Select-Object -ExpandProperty recovery
```

如果 `editor_exit_code` 为 `3762504530`（`0xE0434352`），宿主可能遇到了未处理的 .NET 异常。该退出码本身无法定位根因。先检查上一个程序的实际结果，再打开新的独立会话。可给启动器加 `--no-profile` 排查配置影响。Next 不会自动重放输入。[一次 7.6.11 的中断现场](https://github.com/Drtxdt/Blueberry/actions/runs/50071779863/job/154369738470)与 [PowerShell #28299](https://github.com/PowerShell/PowerShell/issues/28299) 的堆栈相符。保留退出码只改善了诊断，宿主仍可能遇到该异常。

### 更新或回退已有的 Windows Next

从可信的测试记录核对目标程序和当前 Next 的 SHA-256，退出正在使用的 Next 窗口。在仓库根目录运行下列命令，替换两个占位符。脚本只替换独立的 `blueberry-next.exe`。复制后先用原配置验证，再用系统文件替换操作保留旧程序。摘要不符、文件被占用或配置不兼容时会报错。

```powershell
$source = '<新程序的 SHA-256>'
$installed = '<当前 Next 的 SHA-256>'
$receipt = ./scripts/update-next.ps1 -Source ./target/release/blueberry.exe -SourceSHA256 $source -InstalledSHA256 $installed
$receipt.Backup
```

回退时用保存的旧程序做来源，交换新旧摘要。备份从不覆盖。重新打开 PowerShell 后可将 `$receipt.Backup` 换成实际的备份路径。

```powershell
./scripts/update-next.ps1 -Source $receipt.Backup -SourceSHA256 $installed -InstalledSHA256 $source
```

## WSL 与 Linux x86_64

在发行版内部使用 Linux 构建。选择已安装的 Bash、Zsh、Fish 或 PowerShell 7.6。仅使用前三种 Shell 时，可直接运行下面的 Rust 构建。

```bash
cargo build --release --locked --bin blueberry
bash scripts/prepare-next.sh
~/.local/opt/blueberry-next/launch-zsh
# 也可选择 launch-bash 或 launch-fish
```

### 更新或回退已有的 WSL 和 Linux 源码版 Next

以下操作仅用于 `prepare-next.sh` 创建的默认目录。通过 GNU 压缩包安装的版本按[通用包流程](linux-package.md)更新和回退。先核对[本轮测试记录](validation/p7-next.md)中的程序摘要，退出 Next，再将新旧两个程序的 SHA-256 填入变量。使用自己编译的程序时，应核对本次构建的实际摘要。

```bash
source_hash='<新程序的 SHA-256>'
installed_hash='<当前程序的 SHA-256>'
python3 -B scripts/update-next.py target/release/blueberry \
  --source-sha256 "$source_hash" --installed-sha256 "$installed_hash"
```

脚本检查现有配置并备份旧程序，然后只替换 `blueberry-next`。已有备份内容不符、配置不兼容或有另一个更新正在进行时会拒绝切换。输出的备份路径位于用户缓存目录，清理缓存前请另存需要的版本。回退时用原备份作来源，并交换摘要。

```bash
python3 -B scripts/update-next.py "$HOME/.cache/blueberry-cross/saved-next/${installed_hash,,}" \
  --source-sha256 "$installed_hash" --installed-sha256 "$source_hash"
```

### Linux PowerShell 7.6

如需 Linux pwsh 逐键菜单，先准备 [.NET SDK 8.0.425](../global.json)、Python 3 和 Git，在项目根目录改用以下完整构建。首次构建需要下载固定版本的 PSReadLine 和 NuGet 依赖。选择一个尚不存在的安装目录，保留原有 Next。

```bash
python3 -B scripts/prepare-linux-editor.py
BLUEBERRY_LINUX_EDITOR=1 cargo build --release --locked --bin blueberry
bash scripts/prepare-next.sh target/release/blueberry "$HOME/.local/opt/blueberry-pwsh-preview"
~/.local/opt/blueberry-pwsh-preview/launch-pwsh
```

Linux pwsh 入口为本次子进程展开私有 PSReadLine 2.4.5。退出后清理临时目录，用户模块与配置文件保持原样。键入 `git sw`、`Get-Ch`、`Get-Date | Get-Ch` 或 `$env:PA`，可见菜单后用 Tab 填入，Esc 关闭。光标按 UTF-16 与编辑器同步。F6、F7 保留已有的用户绑定。已被占用时可在独立配置的 `[unix]` 更换快捷键。仅原生 Tab 可用时，先用 `doctor --shell pwsh --json` 检查 `shell_capabilities.automatic_supported`，再用 `--no-profile` 排查模块和键位冲突。若构建时未准备 Linux 编辑器，仍可使用 `run --shell pwsh --integration native`。

试用单次会话可直接执行 `./target/release/blueberry run --shell bash`。在 Linux 里，Bash、Zsh 和 Fish 默认启用增强会话。要保留原生补全，可加 `--integration native`。诊断配置冲突可以加 `--no-profile`。默认会话读取已有的 Shell 配置。安装脚本不附带 Fish。如果系统里没有 Fish，且候选目录单独装有 `private/bin/fish`，`launch-fish` 会使用这个副本并自动加上 `--no-profile`。也可以显式传入该参数。父进程与当前编辑器通过会话专用的套接字和命名管道通信。目录权限为 0700。手动打开菜单会暂时切入备用屏幕，退出菜单后恢复原输入行。

| 目标 | 操作 |
| --- | --- |
| 查看并筛选候选 | F6，直接键入关键词，试试 `^sw`、`*vsc` 或拼音 |
| 选择或查看详情 | ↑↓ 或滚轮，F1 详情。可单击选择或双击填回 |
| 选择多个文件 | 输入 `git add ./`，F6 后用 Ctrl+T 标记各项，Tab 填回。能否多选取决于字段和替换范围 |
| 连续补全 | → 预览下一层，Shift+Tab 返回上一层 |
| 修改命令 | 输入 `docker run -p 8080:80 --name web nginx`，F7 选择编辑当前命令，修改主机端口，检查预览 |
| 根据报错找建议 | F7 搜索 `xf`，粘贴脱敏报错，用 Tab 填回建议 |
| 退出 | Esc 或 Ctrl+C 关闭菜单，输入 `exit` 退出会话 |

### 在 Bash、Zsh 和 Fish 里试用自动菜单

从 `launch-bash`、`launch-zsh` 或 `launch-fish` 进入，输入 `py`、`cond`、`ros`、`cd ` 或 `grep --ig`。菜单打开时用 ↑↓ 选择，Tab 填入，Esc 保留原行。Zsh 也可以按 Enter 接受。Bash 和 Fish 的 Enter 仍然提交命令。宽窗口右栏显示选中项的说明。F6 打开可筛选的完整列表，F7 打开工作台。菜单关闭后 Tab 和历史键仍走原来的绑定。Zsh 已有 Enter 绑定不兼容时会提示原因。可在 Next 的配置文件中将 `[unix]` 下的 `automatic` 设为 `false`，新会话仅使用快捷键。

Bash 需要原生 GNU/Linux 构建和支持加载内建命令的 GNU Readline。启动器将内嵌的 Rust 模块写入本次会话的私有目录，仅在子 Shell 中加载。系统禁用加载或临时目录禁止执行时，会提示改用手动菜单。自动菜单只在前台编辑时工作。Fish 3 和 4.0 在编辑器重绘时读取当前行，较新的 Fish 4 在按键绑定中读取原生编辑结果。输入密码或运行其他程序时暂停补全。旧版通过信号唤醒编辑器会干扰 Ctrl+C，已移除。

**Fish 连续输入时的取消风险。** 在 WSL 的 Fish 4.9.3 上，连续输入尚未完整回显时按 Ctrl+C，编辑行可能仍有文字，下一次输入会接在后面。原生和手动入口都能复现，自动入口出现残留的时间更长。取消后先确认编辑行已清空。仍有文字时，可在默认键位下按 Ctrl+U 清除光标前的内容，再检查整行。不要用 Enter 检查是否已取消。

Fish 3.6 / 3.7 在重绘前需要刷新编辑行快照。有自定义缩写时，Blueberry 会提示使用手动补全，避免缩写提前展开。退出本次会话可恢复所有原始按键。

Fish 4.1 及以上使用默认键位且没有自定义通用插入绑定时，自动菜单会暂时关掉未显式配置的行尾灰字预测，避免两个补全器重复查询。想同时看灰字和下拉菜单，可在当前子 Shell 执行 `set -g fish_autosuggestion_enabled 1`。要让每次启动都生效，可将这行放在自己的 Fish 配置中。Blueberry 保留显式设置、vi 模式和手动模式，不写入配置文件或通用变量。

使用手动模式时，Fish 原生灰字、Tab 和历史键照常工作。F6 只处理单行输入，多行粘贴交给 Fish 自己编辑。Fish 4.9.3 第一次补全 Git 分支时偶尔需要多等几十毫秒，详见[分项测量](validation/p7-performance.md#原生-ubuntu-2404-的第十一轮-ci)。

使用 Fish 原生 vi 键位时，插入模式和普通模式各自保留已有的快捷键。比如把插入模式的 F6 绑定到自己的操作后，普通模式仍可用空闲的 F6 打开菜单。在 `[unix]` 下可以更换菜单和工作台的快捷键。自动菜单在插入模式中跟随编辑，按 Esc 回到普通模式时收起。自定义通用插入绑定优先，若逐键菜单没有出现，可用未占用的手动快捷键。

| 试用输入 | 应该看到什么 |
| --- | --- |
| `python -m `、`python3 -m ` | 当前环境和目录中的模块，以及内置的常见用法。发现模块时不导入 Python 代码 |
| `python3 -m pip install --req` | 接着补全 `--requirement`，再选择清单文件 |
| `conda list -n robot ` | 读取目标环境里的包。未知环境不会回退到当前环境 |
| `ls --sort=ext` | 填入 `--sort=extension`，保留管道及后续参数 |
| `conda activate ` | 已初始化 Conda 的 base 和本机已安装环境。切换后重新输入 `python -m ` |
| `ros2 run `、`ros2 launch ` | 加载工作区后先选包，再选程序或启动文件。只读本机 ament 索引，无需启动节点或守护进程 |
| `cd ~/项` | 保留 `~/` 展开，单独引用含空格的后缀 |
| `grep -n 错误 ./` | 在模式后选择路径，也支持 `-e` 和 `-f` |

若缺少命令，在同一 Shell 用 `type python python3 conda ros2 cd grep` 检查。仅安装 python3 时输入 `python3`。确认 Conda 已初始化、ROS 已加载对应发行版或工作区。不同的 Shell 需要使用各自的初始化脚本。

WSL 的 PATH 包含 `/mnt` 时，Linux 原生目录会先生成一份临时索引。挂载盘的完整扫描在后台继续。如果会话已加载兼容的 `zsh-syntax-highlighting`，Next 会在当前 Shell 为它的命令类型查询加一层检查，避免对未完成的首词同步遍历 Windows 目录。仅位于挂载盘的命令可能要等到词尾空格才显示正常语法颜色。实际命令解析与 PATH 保持原样，退出或关闭自动菜单后使用原插件。

Zsh 在提示符处同步命令名和解析工具所需的环境路径。不会发送函数体、别名展开或任意环境变量的值。长 PATH 在后台扫描，索引就绪后会刷新仍停留在原处的输入。后续启动可先读取目录状态匹配的索引并重查执行权限。动态项目结果最多复用 250 毫秒，切换环境后重建缓存。多行输入保留原生编辑行为。

### 中文工作台

在已加载的 ROS 2 工作区按 F7，输入 `yxjd` 或“运行节点”，按 Tab 选中向导，再按 Enter 逐项确认包和可执行程序。用 Shift+Tab 返回并换包时，下一步只列出新包里的程序。输入 `yxqdwj` 选择启动文件，`ckjk` 查看接口类型。Esc 保留原输入，表单完成后回到编辑行。另见[可选实时发现与限制](validation/p4-ros2.md)。

输入 `ckhjb` 查找“查看 Conda 环境中的包”，或用 `dchj` 查找“导出 Conda 环境”。确认前检查预览里的 `-n` 指向目标环境。导出向导使用 `--from-history`，只生成命令，不创建文件。

## 用同一条命令检查回填

1. 输入 `docker run -p 8080:80 --name web nginx`，按工作台快捷键。
2. 选中“编辑当前命令”，再选“主机端口”。在下拉菜单检查当前步骤、选中行和右侧预览。
3. 输入 `3000`，核对预览变成 `3000:80`，确认后编辑行中的 `--name web nginx` 应保持原样。按 Ctrl+C 清空，无需运行示例。

输入 `$env:HTTP_` 可在 PowerShell 查找环境变量名，Unix 则可试 `$PA`。变量名本身也可能敏感。演示或分享截图时请使用临时环境。

## 语言、按键与隐私

Next 使用自身目录的 `config/config.toml` 和 `cache/`。下例可合并到已有配置的同名表，避免重复声明。改动后启动新会话。完整选项见[配置示例](../config.example.toml)。

```toml
[ui]
language = "zh-CN"

[tools.git]
language = "en-US"

[unix]
trigger = "F6"
hub = "F7"
automatic = true

[trigger]
vscode_light = true

[history]
native = false
private = false
record = false
```

- 支持 `auto`、`zh-CN` 和 `en-US`，缺失的翻译保留原文。F5 至 F12 可作为 Unix 快捷键，两个按键必须不同。VS Code 轻量模式关闭自动请求，仍可手动触发。
- 原生历史排序需主动开启 `native`。只统计能识别的命令项。原生 Shell 自己的历史策略独立。隐私模式 `private = true` 停止学习和 Blueberry 历史。不要把密钥粘贴到报错框中。
- 用 `blueberry-next specs search git`、`specs info git` 和 `specs manage` 查看可选补全包。离线提供 git、cargo、uv、dev-tools。可执行 `specs add git`、`specs disable git`、`specs enable git`、`specs update`、`specs rollback git` 或 `specs remove git`。回退需要先成功升级到不同版本。外部包需指定本地文件或明确的 HTTPS 来源与 SHA-256，更新时用 `specs update 包名 --from 来源 --sha256 摘要`。新会话读取安装的规格。详见[规格 SDK](spec-sdk.md)。
- 项目工作流使用 `packs`，独立于命令补全包。动态来源限于已实现的 Rust 提供器和受限的数据文件读取，不接受第三方可执行脚本。

## 验收边界

[PowerShell 双版本对照](validation/powershell/README.md)和 [Bash、Zsh 和 Fish 对照](validation/bash-paired.md)只反映测试集。不能据此推断所有平台的性能。可用 `python3 -B scripts/test-unix-sessions.py ./target/release/blueberry --repeat 60` 和 `python3 -B scripts/test-unix-tmux.py ./target/release/blueberry --repeat 60` 复核真实编辑器。Linux 的 `python3 -B scripts/benchmark-unix.py ./target/release/blueberry bash bash.json` 用 `bash`、`zsh`、`fish` 测手动模式，用 `bash-auto`、`zle`、`fish-auto` 测自动模式。每次使用新的结果文件。自动模式从键入开始计时，手动模式从 F6 开始。冷暖指应用索引。输入回显、首次调用和热查询分别记录。

Windows 使用 `product-probe` 和 `beta-probe --host-mode direct --transport pipe --samples 300`，设置 `BLUEBERRY_LONG_IDLE=1` 后会测量两种索引状态各五个独立的 30 秒进程树窗口。保留[正式验收门槛](qualification-1.0.md)。机器、桌面宿主和运行方式都会影响结果。Windows Terminal、VS Code 的中文输入法候选窗、失焦后恢复、主题与宿主快捷键仍需由维护者实测。macOS 维持预览。

退出 Next 后原版仍可照常使用。若要移除候选版，先备份其中的配置，再只移除 Next 目录。
