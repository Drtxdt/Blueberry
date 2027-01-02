# P7 · 3dd97eec 参数补全试用包

[该提交](https://github.com/Drtxdt/Blueberry/commit/3dd97eecbf1d4a908d2842132fc69cde384b255d)补充了[参数表和命令上下文](p7-catalog.md)。两个本地测试包都以同一干净提交编译，未签名，仍保留 Beta 3 版本号。已安装的 `57070c66` 继续用于[第一套独立对照](p7-holdout-57070c66.md)，下表的试用包与它分开。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `8EC33470D53A4A4FA205047F8DE845D51D881DA1BAE3A848D292B201D4C370C7` |
| Windows EXE | `1E48BCC7FFB47F03918AD63637573F114572C3AE26A5EAD3992D15713116C602` |
| Linux GNU 包 | `ccd97907ec2b6599730068899d9c4a617af4b5a93e1b6e0ecf0847f1f9cefbe6` |
| Linux 程序 | `c38fac3d970e56b6aaae5dc9635a0391cd480e597196feec50b95caf188f57d0` |

Windows 检查 ZIP 的 29 个条目、清单副本、每项大小与哈希、程序来源和构建标志。Linux 初次编译因隔离目录未带共享的 PSReadLine 2.4.5 模块而中断。按原始清单验证并补入 9 个文件后构建成功。归档共 8 个文件，链接 libc、libgcc_s 和 libm，最高 glibc 符号版本 2.34。打包两次，归档内容、文件摘要和外部清单相同。两个平台的依赖通知分别与上版一致。

## 两个独立入口

本机用 [Windows 开发脚本](../../scripts/prepare-development.ps1)和 [Linux 开发脚本](../../scripts/prepare-next.sh)创建附提交号的目录。程序与原包逐字节相同，启动器和可写配置按试用环境独立创建。WSL 未安装系统 Fish，独立入口在找不到系统命令时使用已验证的私有 Fish 4.9.3。没有改写用户的自动启动、Shell 配置、PATH 或已有 Next。退出后使用原入口即可回到上版。

```powershell
& "$env:LOCALAPPDATA\Blueberry-Next-3dd97eec\Blueberry-Next.cmd" --shell pwsh.exe
& "$env:LOCALAPPDATA\Blueberry-Next-3dd97eec\Blueberry-Next.cmd" --shell powershell.exe
```

```sh
~/.local/opt/blueberry-next-3dd97eec/launch-zsh
~/.local/opt/blueberry-next-3dd97eec/launch-bash
~/.local/opt/blueberry-next-3dd97eec/launch-fish
# 若 pwsh 已在 PATH 中
~/.local/opt/blueberry-next-3dd97eec/launch-pwsh
```

## 公开用例与发现的问题

- 使用原包程序的副本，在 WSL 的真实 PTY、临时 HOME 和隔离配置中检查菜单与编辑器读回。Bash、Zsh、Fish 4.9.3 各跑中英文、自动与手动入口，12 项各四次，总计 144/144 进入前三且正确回填。包含中文带空格路径、Python 模块、Conda、管道和 Git 参数依赖。
- 同轮 Linux PowerShell 四组在第 13 项均中断。一次性输入 `Get-Item -ea:S | Out-String` 并发送 13 次向左移动，屏幕停在 `G`。再输入 `i` 后完整显示并读回 `Get-Item -ea:Si | Out-String`，光标位置为 15。分开发送内容与移动的诊断中，手动模式两组完成，自动模式两组仍中断。保留原始连续按键作为回归。
- 参数扩展后，`python -m pip install --req` 的首项变为通用的 `--require-virtualenv`。[既有入口检查](../../scripts/test-pwsh-ide.py)在修复重绘后也暴露了这一变化。

## 随后的源码回归

私有 PSReadLine v1.15 在外层按键队列清空、有待绘制的文字且尚未提交时，用原编辑器补画，再通知菜单。通过[真实 PowerShell 采集测试](../../scripts/test-collector-sessions.py)复现旧版失败后，保留原来的 Ctrl+B 序列、窗口和时限。修复后的 Linux 调试构建在四组长序列中完成 56/56 次回填。pip 调整了 16 个子命令中共享参数组和专用参数组的顺序。逐项比较 1,730 个节点和 6,764 条展开定义，选项内容和其他命令的顺序未变。Linux PowerShell 交互测试、四个 Shell 的双语界面和 40 次 PowerShell 编辑回读通过。

Windows 首轮 ConPTY 回归 112/120。八处差异来自给两个版本设定了相同的 `-LP` 预期。检查无配置会话的 `Get-Command` 和两份离线表，5.1 的 LiteralPath 别名只有 PSPath，7 另有 LP。5.1 的 Get-Content 已能按模糊匹配显示完整参数，Get-Item 还缺这一路径。修复后增加 Get-Item 和共享的 PSPath 别名，保留原例，按版本分别核对。每种编辑器、语言和触发方式各 12 项，合计 144/144 进入前三且正确回填。使用 Windows PowerShell 5.1 的 PSReadLine 2.0.0、2.4.5 和 PowerShell 7.7.0 的 2.4.5，覆盖自动与 F6、中英文。新增的 [Unix 参数排序测试](../../tests/unix_quality.rs)还验证了不适用依赖清单的子命令仍可找到通用参数。

这些改动在 `3dd97eec` 之后。上面的两个试用包仍有重绘、pip 排序和 5.1 部分参数模糊匹配问题。后续原包须重新验证。这里均为功能回归，不能作为新原包的性能成绩或未见任务成绩。
