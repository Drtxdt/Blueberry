# 安装与使用

## 一条命令安装

以下命令默认安装稳定版。试用 [1.0 Beta 3](https://github.com/Drtxdt/Blueberry/releases/tag/v1.0.0-beta.3) 请跳到[指定版本](#指定版本与无人值守安装)。

在 Windows PowerShell 5.1 或 PowerShell 7 中执行下面的命令。

```powershell
(irm 'https://raw.githubusercontent.com/Drtxdt/Blueberry/main/install.ps1').TrimStart([char]0xFEFF) | iex
```

请复制代码块中的完整命令，网址保留单引号，不要使用 `[网址](网址)` 链接格式。命令会移除下载文本开头的 UTF-8 BOM，兼容带 BOM 的旧安装入口。

安装到当前用户目录，无需 Rust。安装末尾选择是否随 PowerShell 启动。之后输入 `blueberry` 即可使用；其他已打开的终端需要重新打开以读取新 PATH。

当前稳定版为 [v0.5.3](https://github.com/Drtxdt/Blueberry/releases/tag/v0.5.3)。

Windows 默认 direct／pipe；`blueberry run --host-mode nested --transport osc` 或 `--transport pipe` 进入 ConPTY 兼容模式。支持矩阵为 PS5.1／PSReadLine 2.0.0、PS5.1／2.4.5、PS7／2.4.5；direct 使用随包提供的对应私有编辑器。

独立启动时建议保留 ZIP 内的 `direct-editors` 目录。这能减少首次准备 PSReadLine 文件的等待。Blueberry 会核对选中版本的目录和文件内容。单独复制 `blueberry.exe`、对应模块不完整或安装路径含分号、方括号等特殊字符时，会在临时目录使用内嵌副本。独立启动不会改写随包模块或启用 Profile 自动启动。

1.0 首次安装推荐直接运行 `blueberry`，按回车跳过自动启动。重复安装时保留已有选择，只有明确要求才启用自动启动。核心包可单独使用。推荐在官方 Windows Terminal 中注册专用入口：`blueberry terminal-profile --install --shell pwsh.exe`；`--status` 查看状态，`--remove` 移除受管 fragment，无参数继续打印配置。已有 profile 自动启动不会因注册入口而自动移除。

修改版 Terminal 是可选增强包，安装在 `<InstallRoot>/components/terminal`。使用 `blueberry terminal install --package <增强包.zip>` 安装；`upgrade --package <增强包.zip>`、`rollback`、`uninstall`、`status` 分别管理其升级、回滚、卸载和状态。组件采用独立版本清单与历史，核心升级保留组件文件及设置；组件回滚携带最新设置。维护前退出该组件的窗口，占用或修改过的文件会报告错误并保留。`blueberry-terminal`（或安装目录的 `blueberry-terminal.cmd`）启动增强组件。旧捆绑目录仍保留启动兼容入口。

Direct 普通终端在输入行下方预留菜单区域，必要时滚动；增强终端握手成功后使用原位置覆层。`doctor --json` 分别报告编译支持、组件安装状态、实际连接和降级原因。未匹配的 PSReadLine 使用手动入口，保留原生编辑与用户绑定；受支持的三个组合继续自动补全。正式版验收仍在进行。

若 PowerShell 提示“此系统上禁止运行脚本”，先运行 `Get-ExecutionPolicy -List` 查看策略。个人电脑可自行执行 `Set-ExecutionPolicy -Scope CurrentUser RemoteSigned`，允许本地安装脚本和 profile 加载；组织管理的电脑请遵循管理员策略。安装程序保留现有执行策略。

## 指定版本与无人值守安装

以下命令安装 1.0 Beta 3。核心包未签名，已知问题见[本次验证记录](v1.0.0-beta.3-validation.md)。

```powershell
$installer = (Invoke-RestMethod 'https://raw.githubusercontent.com/Drtxdt/Blueberry/v1.0.0-beta.3/install.ps1').TrimStart([char]0xFEFF)
& ([scriptblock]::Create($installer)) -Version 1.0.0-beta.3 -NoPrompt
```

`-EnableStartup` 明确开启自动启动；`-NoPrompt` 跳过询问，默认关闭。`-InstallRoot` 可更改安装目录，`-ConfigRoot` 可更改首次配置写入目录；自定义配置目录启动时使用 `--config` 指定文件。

## ZIP 安装

从 [Beta 3 发布页](https://github.com/Drtxdt/Blueberry/releases/tag/v1.0.0-beta.3) 下载核心 ZIP 及同名 `.sha256`，放入同一目录。在下载目录的 PowerShell 里核对 SHA-256。

```powershell
$zip = 'blueberry-v1.0.0-beta.3-windows-x64.zip'
$expected = ((Get-Content -Raw "$zip.sha256").Trim() -split '\s+')[0]
if ((Get-FileHash -Algorithm SHA256 $zip).Hash -ne $expected) { throw 'SHA-256 mismatch' }
```

校验通过后解压即可直接运行 `blueberry.exe`。如果要加入安装管理，可在解压目录执行下列命令，将路径改为原始 ZIP 的位置。

```powershell
.\install.ps1 -PackagePath C:\Downloads\blueberry-v1.0.0-beta.3-windows-x64.zip
```

### 1.0 开发版的 Windows 独立入口

支持 `startup prepare` 的开发版会在安装脚本完成安装或交互式设置结束时，提前把两套私有 PSReadLine 的主 DLL 和对应的桥接 DLL 写入当前用户的临时目录。便携版也可以在解压目录运行 `.\blueberry.exe startup prepare`。Beta 3 没有这个命令。

这条命令不会启动 PowerShell、修改 PATH、写入个人配置或启用自动启动。重复执行时会校验已有文件，发现内容冲突会报错并保留原文件。跳过准备或临时目录被清空后，独立入口仍会在启动时自行检查并补齐所需文件。需要自动启动时再单独选择 `startup enable`。

## 升级、回滚与卸载

0.5.0 起，受管理安装支持下列操作。**请按需选择一条执行。** 升级先下载并校验包，等待相关 Blueberry 会话自然退出后执行。终端会保持打开。

```powershell
blueberry upgrade --check
blueberry upgrade
blueberry upgrade --version 1.0.0-beta.3
blueberry upgrade --package C:\Downloads\blueberry-v1.0.0-beta.3-windows-x64.zip
blueberry rollback
blueberry uninstall
blueberry maintenance status
blueberry maintenance cancel
```

回滚恢复上一套受管文件。卸载移除受管文件、自身添加的 PATH 项及属于该安装的启动区块，保留用户配置和用户修改过的文件。

`blueberry update` 是 `upgrade` 的别名；默认升级只选择正式版，指定版本可选择预发布版。`--package` 不能与 `--check` 或 `--version` 同时使用。排队成功不代表已经完成，使用 `maintenance status` 查看结果；提交开始后不能取消。命令会显示安装目录外的持久维护日志位置，卸载或回滚到不支持新命令的旧版本后仍可读取该日志。

系统限制后台助手独立运行时，操作保持排队，并在后续启动时重试。升级或回滚中断后使用持久事务备份恢复；无法核验的现场保留并阻止继续启动，不覆盖身份已变化的安装。

从 beta.6 等旧版本首次升级到 0.5.0，先关闭旧 Blueberry 会话并重新运行在线安装入口。便携 ZIP 副本需先通过安装入口纳入管理，才可使用这些维护命令。

## 随 PowerShell 启动

```powershell
blueberry startup enable
blueberry startup status
blueberry startup disable
```

这组命令管理 PowerShell 的当前用户 ConsoleHost profile（[Microsoft profile 说明](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_profiles)）。5.1 与 7 分别使用各自的 profile；修改前创建 `.blueberry-*.bak` 备份，重复启用保持一个区块。

启用后，当前用户新开的 PowerShell 会优先加载 Blueberry 提供的 PSReadLine。交互式 ConsoleHost 在当前 Shell 中启动补全后台服务，用户 Profile 中的键位配置继续执行。`-NoProfile`、脚本、非交互和重定向调用会跳过服务启动。

从 v0.5.3 升级会保留原来的启动配置。之前已启用自动启动的用户，运行一次 `blueberry startup enable` 并新开 PowerShell，即可切换到同会话补全。

若启用后回滚到 v0.5.3，回滚程序会恢复原模块，并保留 v0.5.3 可用的自动启动区块。再次升级到 1.0 后，运行 `blueberry startup enable` 可重新启用同会话补全。

启用时，Blueberry 在 Profile 旁的 `.blueberry-editor` 保存原模块清单，把私有 DLL 放入单独的目录。禁用或卸载后，新开的 Shell 会重新使用原模块。已经打开的窗口可以继续使用它加载的 DLL；若系统锁住文件，关闭这些窗口后再次运行 `blueberry startup disable` 可清理剩余私有文件。被用户修改的清单或私有文件会保留并显示位置。

## 本机验收

先运行自动回归：

```powershell
.\scripts\verify-local.ps1 -Shell pwsh.exe
```

再在真实 Windows Terminal 检查：

- `git log --`、`codex exec --`、目录和枚举值的菜单选择及接受。
- 中文输入法、emoji、光标中间编辑，确认右侧文本和撤销正常。
- F1 长详情翻页、关闭后的选中项恢复。
- 输入“查看分支”后按 Ctrl+Alt+F，用 Tab 接受 `git branch`。
- 窄窗口、缩放和主题颜色；已配置 Nerd Font 时检查对应图标。
- 自动启动启用、关闭，以及退出 Blueberry 后继续使用 PowerShell。

出现问题时附上 `blueberry doctor`、PowerShell/PSReadLine 版本及复现步骤。

## 故障诊断与反馈

先记录 `blueberry --version`、`blueberry doctor --json`、实际宿主模式、PowerShell／PSReadLine 和终端版本，再提供最短复现、预期与实际结果。诊断输出可能包含本机路径，分享前检查。通过仓库 Bug 模板提交；真实终端操作清单见 [1.0 验收说明](qualification-1.0.md)。
