# Linux x86_64 GNU 安装与回退

本包面向 Ubuntu 22.04 及以上版本和兼容的 x86_64 GNU/Linux。安装和管理需要 Python 3.10 或更高版本。日常使用直接启动二进制文件，选择已安装的 Bash、Zsh、Fish 或 PowerShell 7.6。Bash 的逐键菜单需要支持加载内建模块的 GNU Readline。系统禁用模块时仍可用 F6。不要用 sudo 安装。

## 先独立试用

把同一次构建的 `manage-linux.py`、`SHA256SUMS`、JSON 清单和 `.tar.gz` 下载到空目录。先用可信发布记录核对管理脚本与归档的 SHA-256，再执行以下命令。随包校验文件用于检查传输损坏，无法单独证明来源。候选包不覆盖原有源码版 Next，不改 PATH、默认终端或自动启动。

```bash
sha256sum -c SHA256SUMS
python3 -I manage-linux.py install ./*.tar.gz --sha256 "$(awk '/\.tar\.gz$/ {print $1}' SHA256SUMS)"
python3 -I manage-linux.py status
~/.local/opt/blueberry-next-gnu/current/blueberry-next run --shell zsh
```

可把 `zsh` 换成 `bash`、`fish` 或 `pwsh`。试试输入 `grep --ig`，用 Tab 填入，Esc 关闭。使用 `exit` 退出。下次直接运行最后一行即可。启动遇到配置冲突时可加 `--no-profile`。私人配置和缓存放在 `~/.local/opt/blueberry-next-gnu/{config,cache}`，独立于 `~/.local/opt/blueberry-next`。旧的开发版、Dev 与 Beta 都可以继续使用。

### Linux PowerShell 的运行时选项

增强入口使用私有 PSReadLine。为减少停止输入后的后台编译，它在当前 pwsh 中保留分层编译，立即开始统计调用次数，关闭动态 PGO，并把方法升级编译的调用阈值设为 128。选择这个值的依据见[原包对照](validation/p7-performance.md#原生-ubuntu-2404-的第二轮-ci)。此设置也会影响本次会话里运行的其他 PowerShell 脚本。长时间运行计算任务时可以自行选择运行时策略。

只有在未设置对应的 .NET 编译选项（含 `DOTNET_TC_CallCountThreshold`、`COMPlus_TC_CallCountThreshold`）及 `DOTNET_STARTUP_HOOKS` 时才启用这组设置。随包校验的 UnixBridge 在用户配置脚本运行前移除四个临时环境变量。它们不会传给从配置脚本或编辑会话启动的程序。要保留动态 PGO，可单次指定 `DOTNET_TieredPGO=1`，例如

```bash
DOTNET_TieredPGO=1 ~/.local/opt/blueberry-next-gnu/current/blueberry-next run --shell pwsh
```

## 可选的常驻启动

```bash
python3 -I manage-linux.py enable zsh
python3 -I manage-linux.py disable zsh
```

任选一个命令执行，重新打开对应终端生效。默认关闭。可分别选择 Bash 的 `~/.bashrc`、Zsh 的 `$ZDOTDIR/.zshrc`（默认在主目录）、Fish 的 `fish/config.fish` 或 pwsh 的 `powershell/Microsoft.PowerShell_profile.ps1`。后两者相对 `$XDG_CONFIG_HOME`，默认 `~/.config`。启停时请使用相同的环境和用户。只支持普通交互会话。新终端直接启动子编辑器，它会读取原有用户配置。登录参数、定制宿主和嵌套会话请使用独立入口。

管理器仅移除自己加入的完整标记段，保留段外的内容。链接文件、特殊脚本头或被编辑的标记需要手工核对，请用独立入口。已有其他自动启动工具时，先排查冲突，再选择是否启用。

## 升级与回退

新建目录下载新版，核对摘要后重新运行安装命令。所有包文件通过检查，且新程序能读取配置后才原子切换当前入口。中断后可再次运行相同命令。已有会话请先正常退出。执行回退会切回安装前的程序，配置和工作台数据沿用当前内容。

```bash
python3 -I manage-linux.py rollback
python3 -I manage-linux.py uninstall
```

按需选用其中一行。卸载会移除受管程序和未修改的常驻标记，保留配置、缓存和自建文件。管理脚本也保存在每份安装的 `current/manage-linux.py`。需要时可从下载目录再运行。稳定渠道需在子命令前加 `--stable`，只接受正式版本，入口为 `~/.local/opt/blueberry-gnu/current/blueberry`，使用标准 XDG 数据目录。

## 来源

清单列出构建提交、源码链接、依赖库和各文件摘要。私有编辑器来源与文件摘要在 `psreadline.json` 和 `editor.json`。安装包不附带任何 Shell、PowerShell 本体或 Windows 组件。依赖通知见 `THIRD-PARTY-NOTICES.txt`。Fig 2.675.0 归档内 LICENSE 为 MIT，npm 元数据标为 ISC，两者有差异。
