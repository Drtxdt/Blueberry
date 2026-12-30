# 第七阶段 Next 试用与证据

## 开发复查

[`c93d3629` 原包、CI 及取消对照](p7-c93d3629.md)已复核。P7 未通过。PowerShell 7.7.0 在产品和原生对照中均因 Ctrl+C 异常退出。WSL 的 96 格中有 5 格首项超限，均在 Fish。独立 Fish CI 与汇总验收失败。自动入口还有快速输入后取消残留，以及旧版 Fish 中断后键位失效的问题。保留现有 Next。

[`02913f2c` 的随包编辑器、Fish vi 和终端回归](p7-02913f2c.md) · [Windows](p7-02913f2c-windows.json) · [WSL Fish](p7-02913f2c-fish.json) · [vi 缩放](p7-02913f2c-vi-distros.json) · [pwsh](p7-02913f2c-pwsh.json) · [CI](p7-02913f2c-ci.json)

**P7 未通过。** Windows 启动 12/12 组、热编辑 72/72 格达标。两版 PowerShell 共 720 次前台中断完成，保留此前的退出风险。WSL 热编辑 90/96 格达标，Fish 自动首项六格超限。pwsh 有一场未见提示符，单独诊断另一次未完成强制退出。Fish vi 快捷键和缩放修正已在六套镜像及 WSL 的隔离会话验证，待新包确认。主 CI 35 项成功、4 项跳过。保留 `25bd0735` 试用入口。

[`cd0f5600` 的独立启动、Fish 回显与 ROS 2 话题发现](p7-cd0f5600.md) · [Windows](p7-cd0f5600-windows.json) · [WSL Fish](p7-cd0f5600-fish.json) · [启动对照](p7-cd0f5600-layout.json) · [ROS 2](p7-cd0f5600-late.json) · [CI](p7-cd0f5600-ci.json)

**P7 未通过。** Windows 启动 11/12 组、热编辑 72/72 格达标。PowerShell 7.7.0 第 59 轮前台中断退出。WSL 热编辑 89/96 格达标，Fish 自动首项有七格超限。云端 Jazzy 在取消节点查询后漏掉手动查询的话题。随包模块减少了新目录启动时的首次等待，八组对照中仍有一组中位数超过 50 ms。延迟创建话题的实验覆盖了部分迟到情况，CI 的漏报原因待确认。保留 `25bd0735` 试用入口。

[`ad4d545f` 的 Fish 菜单、前台中断与 ROS 节点回查](p7-ad4d545f.md) · [Windows](p7-ad4d545f-windows.json) · [WSL Fish](p7-ad4d545f-fish.json) · [分段对照](p7-ad4d545f-experiments.json) · [ROS 2](p7-ad4d545f-ros.json) · [CI](p7-ad4d545f-ci.json)

**P7 未通过。** Windows 启动 12/12 组、热编辑 72/72 格达标。PowerShell 7.7.0 在第 57 轮第一次前台中断退出。WSL 热编辑 90/96 格达标，Fish 自动 Git、Cargo 和手动 Git 的首项超限。云端 Jazzy 在话题后回查节点时没有找到发布者。修复后的隔离调试程序通过三套 ROS 镜像，另测取消和回收边界。保留 `25bd0735` 试用入口。

[`54dec402` 安装预备、中断与 Fish 函数切换](p7-54dec402.md) · [Windows](p7-54dec402-windows.json) · [WSL Fish](p7-54dec402-fish.json) · [其余六个入口](p7-54dec402-wsl.json) · [CI](p7-54dec402-ci.json)

**P7 未通过。** Windows 启动 12/12 组、热编辑 72/72 格达标，PowerShell 7.7.0 第 17 轮中断退出。WSL 热编辑 90/96 格达标，Fish 首项超限。云端独立 Fish 4.9.3 自动 Cargo 暖缓存首项为 8.035 ms。另复现 F6 显示已删除函数，已在隔离调试版验证修正。继续使用下方的 `25bd0735`。

前几轮记录见 [`6395b91e`](p7-6395b91e.md)、[`0c2b0f0d`](p7-0c2b0f0d.md)、[`ff06b0c5`](p7-ff06b0c5.md)。

[`625c0516` 开发包、方向键与 ROS 2 取消后恢复](p7-625c0516.md) · [逐格复算](p7-625c0516.json) · [Windows 对照](p7-625c0516-geometry.json) · [Fish 调度计数](p7-625c0516-fish.json) · [CI 制品](p7-ci-52513406538.json)

**P7 未通过。** 本机 Windows 热编辑 62/72 格达标，启动 11/12 组达标。WSL 热编辑 92/96 格达标。主 CI 中 GNU 的 Fish 自动 Cargo 冷查首项超限，Jazzy 在取消后重新查询时漏掉应用话题。保留已知的 PowerShell 7.x 中断退出记录。继续使用下方的 `25bd0735`。

[`02d60075` 开发包、PowerShell 清空与 Fish 逐键开销](p7-02d60075.md) · [逐格短测](p7-02d60075.json) · [导航分段](p7-02d60075-clocks.json) · [Fish 交叉对照](p7-02d60075-fish.json) · [CI 制品](p7-ci-52482127890.json)

**P7 未通过。** 本机 Windows 热编辑 65/72 格通过，WSL 为 94/96 格。本机 WSL 与 CI 独立 Fish 4 作业均在自动模式的 Cargo 首项超限。CI 的 Zsh 和 Windows 中断回归通过，保留 PowerShell 7.7.0、7.6.11 的历史退出。继续使用下方的 `25bd0735`。

[`e906a254` 开发包、Zsh 中断与 Fish 轮询](p7-e906a254.md) · [逐格短测](p7-e906a254.json) · [稳定性](p7-e906a254-stability.json) · [Zsh 复现](p7-e906a254-zsh.json) · [Fish 对照](p7-e906a254-fish.json) · [CI 制品](p7-ci-52349256468.json)

**P7 未通过。** 本机 Windows 热编辑 70/72 格通过，Git 命中和模糊匹配未命中超限。连续稳定性七组各 60 轮均通过。WSL 热编辑 95/96 格通过，Fish 自动 Cargo 暖态首项 P95 为 9.341 ms。CI 的 Zsh 第 56 轮中断后候选缺失。另复现并修复了 Zsh 整行召回沿用旧选择的问题，减少 Fish 读取缓冲非空时的重复终端查询。保留 `25bd0735` 试用入口和下文回退步骤。

[`740c8fa4` 开发包、连续输入与程序集](p7-740c8fa4.md) · [逐格短测](p7-740c8fa4.json) · [中断与稳定性](p7-740c8fa4-stability.json) · [六版 Fish 对照](p7-740c8fa4-fish.json) · [CI 制品](p7-ci-52325745715.json)

**P7 未通过。** Windows 热编辑 72/72 格达标，5.1 配 2.0.0 的冷独立启动增量中位数 57.930 ms。WSL 热编辑 92/96 格达标，四个超限首项都在 Fish。本机中断检查通过，CI 的 PowerShell 7.6.11 在第 51 轮退出，Ubuntu 的 Fish 3.7.0 漏刷。临时替换适配器后六版 Fish 的 96 个会话均通过，待新包复查。保留 `25bd0735` 试用入口与下文回退方案。

[`01ec9aba` 开发包与延迟诊断](p7-01ec9aba.md) · [逐格短测](p7-01ec9aba.json) · [中断与稳定性](p7-01ec9aba-stability.json) · [原生嵌套对照](p7-01ec9aba-native.json) · [CI 制品](p7-ci-52296295366.json)

**P7 未通过。** Windows 热编辑短测 72 格达标。WSL 通过 94/96 格，Fish 自动模式 Cargo 首项冷、暖分别为 10.3563、10.9125 ms。PowerShell 7.7.0 从父 Shell 启动的会话在第 18 轮中断测试时异常退出。保留 `25bd0735` 试用入口与下文回退方案。

[`1814e3a2` 开发包与读键诊断](p7-1814e3a2.md) · [逐格短测](p7-1814e3a2.json) · [清行与新输入](p7-1814e3a2-preceding.json) · [Fish 分段](p7-1814e3a2-fish.json) · [CI 制品](p7-ci-52257467354.json)

**P7 未通过。** Windows 短测中首项、完整菜单、导航分别有 41、4、14 格超限。WSL 的 Fish 自动和手动合计 6 格首项超限。PowerShell 中断退出仍未解决，ROS 2 Jazzy 在 CI 漏报节点。试用版仍为 `25bd0735`，沿用下文回退步骤。

[`221712c4` 终端、输入追踪与中断对照](p7-221712c4.md) · [逐组数据](p7-221712c4.json) · [交互与稳定性](p7-221712c4-regressions.json) · [开发 CI 十七份制品](p7-ci-52239159599.json)

本机 Windows 短测的首项、完整菜单、导航分别有 36、3、7 格超限。5.1 配 2.0.0 冷独立启动增量中位数 74.657 ms。7.7.0 和 7.6.11 中断前台程序时分别在第 50、21 轮退出。WSL 的 Fish 自动首项有 3/96 格超限。手动保留原生灰字、Tab、历史和用户键位。P7 未通过，保留现有 `25bd0735`。

[`806a67e4` 两平台短测、嵌套兼容性与原生缩放](p7-806a67e4.md) · [逐组数据](p7-806a67e4.json) · [开发 CI 十七份制品](p7-ci-52202286281.json)

WSL 八入口短测达标。Windows 5.1 配 PSReadLine 2.4.5 独立暖启动增量中位数为 51.145 ms，开启说明后首项、完整候选和导航分别有 6、1、1 格超限。另有 5.1 配 2.0.0 的可选 Terminal 工作流在扩宽时出现提示符错位。P7 未通过，保留现有 `25bd0735`。

[`9934830a` Fish 回填、八入口与提示符复现](p7-9934830a.md) · [逐组数据与回放结果](p7-9934830a.json) · [开发 CI 七份制品](p7-ci-52194879782.json)

两版 Fish 的旧回复用例在 GNU 原包通过。WSL 自动首项仍有 3/96 格超限。Windows PowerShell 5.1 的 OSC 初始提示符超时已在原始数据回放中复现。修订后本机 OSC、管道会话命令快照各过 100 轮，仍需干净原包验证。P7 未通过。

[`c45a1ce9` Windows 完整矩阵、附加启动与 Fish 旧回复](p7-c45a1ce9-windows.md) · [逐组数据](p7-c45a1ce9-windows.json) · [未读回复对照](p7-c45a1ce9-fish-replies.json) · [开发 CI 制品](p7-ci-52173901545.json)

Windows 720 对启动、21,600 次热编辑与导航、60 个空闲窗口达标。7.7.0 的附加启动 30 对增量中位数为 56.301 ms，该项失败。Fish 3 和 4 旧回复误填已在隔离会话复现，按请求编号核对后通过回归。开发 CI 的独立 Fish 4 自动 Cargo 冷暖均超限。P7 未通过，保留现有 `25bd0735`。

[`c45a1ce9` 私有编辑器、回显与跨平台复查](p7-c45a1ce9.md) · [性能和对照](p7-c45a1ce9.json) · [Linux PowerShell](p7-c45a1ce9-bridge.json) · [交互与中断](p7-c45a1ce9-tests.json) · [开发 CI 制品](p7-ci-52155930593.json)

Linux PowerShell 在 WSL、Ubuntu 24.04 和 Debian 13 确认恢复逐键菜单。Windows 三组合短测通过。7.7.0 加测 7,200 次热编辑与导航，24 格首项、完整菜单、导航的 P95 最大值分别为 1.8338、1.9247、1.1222 ms，超限格数依次为 0、0、0。四种组合中断各通过 60 轮，保留此前异常退出。WSL 八入口短测有三格 Fish 4 自动首项超限，手动模式保留原生灰字、Tab 和历史。P7 未通过，仍可试用下方的 `25bd0735`。

[`564cf3a6` 首次导航、启动与连续输入](p7-564cf3a6.md) · [逐组数据](p7-564cf3a6.json) · [交互与中断](p7-564cf3a6-tests.json) · [开发 CI 制品](p7-ci-52137960334.json)

5.1 首次导航提速。Windows 的 72 格热编辑与导航均达标，5.1 配 2.0.0 冷独立启动增量中位数 56.95 ms。7.7.0 在第 16 轮中断外部程序时退出。WSL 的 Fish 自动 Cargo 冷暖首项超限，手动模式保留原生灰字、Tab 和历史。P7 未通过，仍使用下方的 `25bd0735`。

[`9f19b108` 加载行、导航与跨平台回归](p7-9f19b108.md) · [逐组数据](p7-9f19b108.json) · [交互、中断与 Fish 对照](p7-9f19b108-tests.json) · [ROS 2 话题后查询节点](p7-ros.md#话题可见后再查节点)

Windows 开发筛查中，5.1 配 PSReadLine 2.4.5 的首项有 9 格、导航有 1 格超限。两个宿主各完成八组交替诊断，未证实稳定提速。四种组合中断各过 60 轮，仍保留上版异常退出记录。未替换并行试用版。P7 未通过，第二套题仍封存。

[Windows 系统索引加载期间的补全](p7-windows-cold.md) · [Fish 光标、灰字及输入延迟](p7-fish-62e050e3.md) · [第一套独立对照](p7-holdout-57070c66.md)。这些检查保留了原始失败与中断记录。

## 并行试用版 `25bd0735`

[试用、回退与完整结果](p7-25bd0735.md) · [本机分组](p7-25bd0735.json) · [交互、中断和交替诊断](p7-25bd0735-tests.json) · [云端制品](p7-ci-52060192820.json)

Windows 建议先用 5.1。7.7.0 有六组首项超限，中断前台程序时第五轮异常退出。WSL 八入口本次达标，保留同包另一批 Fish 自动首项超限记录。手动模式保留原生灰字、Tab 和历史。两端按提交号并行安装，退出后可回到下方的 `050fe6e6`。P7 仍未通过。

## 并行试用版 `050fe6e6`

[启动命令、复测数据与已知风险](p7-050fe6e6.md) · [本机性能](p7-050fe6e6.json) · [中断对照与交互](p7-050fe6e6-tests.json) · [云端制品](p7-ci-52011627621.json)

这一版在 Windows 和 WSL 各有带提交号的独立目录。退出试用窗口后可直接使用原 Next。Windows 本机性能矩阵通过，但 PowerShell 7 中断原生程序仍有进程退出风险。WSL 的 Fish 4 手动和自动首项均有超限。保留原生灰字和所有硬门槛。

## 试用版 `f33e7776`

Windows 和 WSL 的独立 Next 已从 `57070c66` 更新到 [`f33e7776`](https://github.com/Drtxdt/Blueberry/commit/f33e7776c1d4469334171a760b0d15cd1829d588)。原有配置、启动器、Beta、Dev 和自动启动设置保留。版本号仍显示 Beta 3，运行 `doctor --json` 核对 `build.commit`。开发包未签名。[试用和回退](#试用和回退) · [本机与 CI 分开复算](p7-f33e7776.md) · [本机分组](p7-f33e7776.json)

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `55273C403982CBBD3DF269656D267701C198719F107DEF5FE16372A6F2505E80` |
| Windows EXE | `C194F4841FEA1424E6DC64C1A42CEF1196891D514040160DF90510442E9CBE47` |
| Linux GNU 包 | `817ceb8cc5a230612c0e45fdff701cecb3720b7a27bdf9b194b9be23e7a73061` |
| Linux 程序 | `8aa9e9fc2ebb9330aae1bf7d2da26d26b1e9b247234b834d489c4c239a43387b` |

1. Windows 在 PowerShell 中运行 `& "$env:LOCALAPPDATA\Blueberry-Next\Blueberry-Next.cmd"`。启动后立即输入 `Get-Ch`，检查系统索引就绪前后的下拉菜单。关闭说明后另试 `cargo build --features `。
2. 在 WSL 运行 `~/.local/opt/blueberry-next/launch-zsh`。试用 `py`、`cond`、`ros`、`cd ./`、`grep --ig`。Fish 另测 `grep --i` 后继续输入 `g`，确认光标和 Tab 回填。手动入口保留原生灰字、Tab、历史键与显式偏好。
3. Linux PowerShell 使用 `~/.local/opt/blueberry-next/launch-pwsh`，要求当前会话能找到 `pwsh`。本机只有独立测试版时，可用 `PATH="$HOME/.cache/blueberry-cross/pwsh-7.6.6/files:$PATH" ~/.local/opt/blueberry-next/launch-pwsh`。该写法用于 Bash 和 Zsh，不修改启动文件。
4. Windows 备份位于 Next 目录下的 `previous-39939eb.exe.bak`，WSL 备份位于 `~/.cache/blueberry-cross/saved-next/5f775e185262151ed0bb23872fc9b96cadefcbb2ad74a82ee090e44bdd0f0c7b`。使用下方 `57070c66` 的程序摘要作为恢复来源摘要，使用本表的程序摘要作为当前安装摘要。

**P7 仍在进行。** Windows 5.1 配 PSReadLine 2.4.5 关闭说明时，以及 Fish 4.9.3 的自动入口，Cargo 首项仍有超限。第一套独立对照已全量完成，冻结版未达标，第二套保持封存。

## 并行试用版 `55f3ddc4`

[独立试用入口、原包摘要与复测说明](p7-55f3ddc4.md) · [后续开发包与 Fish 按键复查](p7-c9337d9b.md)。这版修复了连续按键后的 PowerShell 重绘、pip 参数顺序和 Windows PowerShell 5.1 参数模糊匹配。公开回填测试在 Windows 上通过 144 项，WSL 上通过 224 项。保留旧入口和独立对照的冻结包。新版本仍需完成性能和桌面验收。

## 并行试用版 `3dd97eec`

[Windows 与 WSL 入口、程序摘要和已知问题](p7-3dd97eec.md) · [参数表与命令用法](p7-catalog.md)。原 Next 继续用于独立对照。这份试用版使用带提交号的单独目录，退出后可直接回到原入口。后续修复见上方 `55f3ddc4`。

## 试用版 `57070c66`

Windows 和 WSL 的独立 Next 已从 `638639e1` 更新到 [`57070c66`](https://github.com/Drtxdt/Blueberry/commit/57070c66073e912639610808916bce06a305c1f7)。这一轮固定用下表的两个本地原包做独立对照。开发包未签名，仍显示 Beta 3，运行 `doctor --json` 查看 `build.commit`。[试用和回退](#试用和回退) · [本机矩阵与中断记录](p7-57070c66.md) · [分组数据](p7-57070c66.json)

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `C314C019255CCD991F12078A04E2A64EB010F2973BFEE7EC34FB62F922136596` |
| Windows EXE | `39939EBEA88D818C091B4C68D0314560636BDBE98E50F271065721CC1B3BBB47` |
| Linux GNU 包 | `2c26f9746835acd1a675b4342eccc7e227e357fa490d55b7e30ecb8ac35722fd` |
| Linux 程序 | `5f775e185262151ed0bb23872fc9b96cadefcbb2ad74a82ee090e44bdd0f0c7b` |

1. WSL 用 `~/.local/opt/blueberry-next/launch-zsh`，在已加载相应环境时依次试 `py`、`cond`、`ros`、`cd ./` 和 `grep --ig`。在 Fish 手动模式下输入 `git sw`，按 F6、Esc 检查原行、灰字和 Tab。按 Ctrl+C 后确认清行再输入下一条。[Fish 4 原生按键交接仍有极短的中断风险](p7-0f4a8299.md)。
2. Windows 在 PowerShell 中运行 `& "$env:LOCALAPPDATA\Blueberry-Next\Blueberry-Next.cmd"`。输入 `git sw` 后检查方向键、分栏、Tab 和取消。另试中文输入法组词、窄窗、选区和历史折行。
3. 已核验上版的两个程序摘要，见下方 `638639e1`。Windows 备份在 Next 目录的 `previous-7ad72e5.exe.bak`。WSL 在 `~/.cache/blueberry-cross/saved-next/fac1725ae1af40cd7ba68547c96d301dfbfdd869044342ba328cf3a0c9d8180f`。保留原配置、启动器、Beta、Dev 和自动启动选择。

### 本次结论

本机完整的 Windows 和 WSL 性能分组通过，三轮未完成的 Windows 采集分别保留。Fish 手动入口保留原生灰字与显式设置。真实桌面、输入法、作者验收和独立对照分开记录，P7 仍在进行。

## 试用版 `638639e1`

Windows 和 WSL 已从 `4398a304` 更新到独立 [Next `638639e1`](https://github.com/Drtxdt/Blueberry/commit/638639e1e3f2133f0703c0577118993c15a5c15a)。开发包未签名，版本号仍为 Beta 3。用 `doctor --json` 核对 `build.commit`。[试用和回退](#试用和回退) · [Fish 交接与原生中断时序](p7-0f4a8299.md)

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `ABE429BD156297BB31E164C8EF809D7B3D0B6566B0C4268692E16C3AAA680F9C` |
| Windows EXE | `7AD72E53CAE2EC21D2863EEC844C55D737FD111ECFB47CE0F975CB13286165B5` |
| Linux GNU 包 | `d9e687cdfc88306339f7f162ee0120009777efee519f139163f9fe8442a296a3` |
| Linux 程序 | `fac1725ae1af40cd7ba68547c96d301dfbfdd869044342ba328cf3a0c9d8180f` |

1. WSL 运行 `~/.local/opt/blueberry-next/launch-fish`。手动模式保留原生灰字、Tab、历史和显式偏好。输入 `git sw`，按 F6 再按 Esc，原文应保留。再按 Ctrl+C，确认已清行再继续。另试自己设定的中断绑定。Fish 4 返回原生编辑器的极短时间内仍有丢中断风险。
2. Windows 在空行按 ↑ 回到历史，接着按 Tab 应沿用原生补全。再修改正文，检查菜单是否恢复，尤其要看长路径导致命令折行的情况。
3. 配置、启动器、Beta、Dev 和自动启动设置保留。Windows 备份为 Next 目录的 `previous-cd1133f.exe.bak`，WSL 备份为 `~/.cache/blueberry-cross/saved-next/8479354b741a83367e00acc73c0db60cf4c16769d87218bcd0008ee7d6b8479f`。回退来源的两个程序摘要见下方 `4398a304` 一节。

### 本机验证

- [原包性能与失败记录](p7-638639e1.md)包含 720 对 Windows 启动、21,600 次热编辑与导航、60 个空闲窗口和 WSL 八入口。Windows 本机分组均过，WSL 的 Fish 4 手动 Git 有一组、自动 Git 与 Cargo 共四组首项超过 8 ms。手动原生灰字保留。
- Windows 原包三种组合各通过 25 项 ConPTY 回归，更新后三种组合各复核 3 项。PowerShell 7.7.0、PSReadLine 2.4.5 的外部进程中断、缩放断开、挂起工具恢复均为 60/60。120 份中断跟踪各有 9 次读取开始，编辑器退出码均为 0。
- 空行历史长测首次在第 1 轮报告 Tab 超时。屏幕保留了行末 `git st` 和下行 `atus`，旧断言只查单行。修正测试读取光标前的软折行，排除旧行和未接受的预测。使用同一 EXE、等长目录重新执行全部 60 轮，每轮的两种延迟均通过。另在两套 PowerShell 5.1 中复核。原失败保留。
- WSL 的 Bash 5.1、Zsh 5.8.1、Fish 3.3.1 和 4.9.3 各通过 60 轮 PTY、60 轮 tmux。Fish 3.7.0 另测交接。安装前后复核干净和日常 Zsh、Bash、两版 Fish、Linux pwsh 与双语菜单。两端均已在隔离目录演练安装回退。
- ROS 2 Humble、Jazzy、Lyrical 分别通过 12、11、11 个发现事件。GNOME Terminal、Konsole 和 kitty 在独立 Xvfb 显示器上各通过七项检查。实机输入法、桌面快捷键和作者验收仍待完成。

## 试用版 `4398a304`

Windows 和 WSL 的独立 Next 已从 `c5f25b1b` 更新到 [`4398a304`](https://github.com/Drtxdt/Blueberry/commit/4398a304a68e3e9d6c45406f90bb055adcc4e2a8)。本机未签名开发包仍显示 Beta 3。用 `doctor --json` 核对 `build.commit`。[试用和回退](#试用和回退) · [本机与云端结果](p7-4398a304.md) · [分组与摘要](p7-4398a304.json)

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `F337C645B6F6086E68520E40F0D5E66889C4AD3878E761AD510F5FA043F80ABA` |
| Windows EXE | `CD1133F6347280AFD6B1E53557248945436B7C9658CA4E146BDD754BC0C263B5` |
| Linux GNU 包 | `80d7758dd0c91cb74b50023d05baf501596c6d8f716babf945b72a1dbfbd8aee` |
| Linux 程序 | `8479354b741a83367e00acc73c0db60cf4c16769d87218bcd0008ee7d6b8479f` |

1. 在 Fish 4 手动模式输入 `git sw`，按 F6 展开，Esc 取消后检查原生灰字和 Tab。自动模式另试 `cargo build --features `。本机自动菜单连续输入仍有首项超限。
2. 已在测试域开启 ROS 2 实时发现时，取消节点查询，五秒内用 F6 重新展开话题。应能看到正在运行的发布者。恢复时最多多一次发现握手，默认仍关闭实时发现。
3. 两端保留启动器、配置、Beta、Dev 和自动启动设置。Windows 上一版在 Next 目录的 `previous-430f429.exe.bak`，WSL 上一版在 `~/.cache/blueberry-cross/saved-next/09e99babb5b217450b6091ac8afdf9bbef376c1bf9fc9470bd2b35fc47651ad0`。

## 试用版 `c5f25b1b`

Windows 和 WSL 独立 Next 已从 `12255d20` 更新到 [`c5f25b1b`](https://github.com/Drtxdt/Blueberry/commit/c5f25b1bdebb5a67dc340101df1fc9d29a8839c3)。仍用[已有入口](#试用和回退)，本地未签名开发包仍显示 Beta 3，请用 `doctor --json` 核对 `build.commit`。[复测与未通过项](p7-c5f25b1b.md) · [逐组数据](p7-c5f25b1b.json)

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `5826846DD7D38A927F6DFDBA405EB00CBDD1B55C90C80A46F506759A9B929D17` |
| Windows EXE | `430F42925BE13B42E73F471D9F3855D0EA78BEA7A4DDC7AC114791FE147BB474` |
| Linux GNU 压缩包 | `012c5a159a52eda590ad4bc309c01b1b01c75e3216fe4a426f2a994d4963d65f` |
| Linux 程序 | `09e99babb5b217450b6091ac8afdf9bbef376c1bf9fc9470bd2b35fc47651ad0` |

1. 运行 `~/.local/opt/blueberry-next/launch-fish`。在 `grep  中文🫐` 的两个空格之间输入 `--ig`，用 Tab 补全。应得到 `grep --ignore-case 中文🫐`，光标在选项末尾。按 Ctrl+C 清行。
2. 在手动入口输入 `git sw`，用 F6 唤起、Esc 取消，确认原生灰字、历史和 Tab 仍按原来的设置工作。
3. Windows 用原有 Next 启动器，输入 `git sw`，试试连续方向键和回填。

两端都核对了安装前后配置、启动器及上一版程序的摘要。Windows 的备份是 Next 目录中的 `previous-a6a2e7e.exe.bak`，WSL 为 `~/.cache/blueberry-cross/saved-next/8216b287997eeefbb591073432338ec620359a5ae1e555f18237cf685e100dd8`。未改 Beta、Dev 或自动启动设置。

## 试用版 `12255d20`

Windows 和 WSL 的独立 Next 均从 `0f0ecdb5` 更新到 [`12255d20`](https://github.com/Drtxdt/Blueberry/commit/12255d202f48f105bc8609cb95fa446d292c8da5)。沿用[已有入口](#试用和回退)，未签名的开发包仍显示 Beta 3。可查 `doctor --json` 中的 `build.commit`。[复测与未通过项](p7-12255d20.md) · [逐组数据](p7-12255d20.json)

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `6AC1C281EE68D6F5FA1D7F0416482178E0CB12B8511513182722B65647337E16` |
| Windows EXE | `A6A2E7EA26E7C1FB45545ABF6BFE0CE854B9514B89765D8857AE96BB7EB42BB5` |
| Linux GNU 压缩包 | `9ce2883178a010036ebaef2b707c650b00bb0b80c1c915a5647fb9625675641e` |
| Linux 程序 | `8216b287997eeefbb591073432338ec620359a5ae1e555f18237cf685e100dd8` |

- 在 Windows Next 输入 `git sw`，连续按下方向键，再反向移动后按 Tab。核对填入的是最后高亮的候选。按 Ctrl+C 清行。
- 在 WSL Fish 输入 `cargo build --features `，试试继续编辑和撤销。手动模式保留原生灰字，按 F6 打开菜单，Esc 关闭后可用原生 Tab 和历史键。
- 两端只替换独立 Next 程序，配置和启动器摘要不变。Windows 上一版为 Next 目录内 `previous-725101f.exe.bak`，WSL 为 `~/.cache/blueberry-cross/saved-next/a7c7b26ba4320e3b4f2906dd81594a42edba8bdf57d156d5d91704a6bd7a0a9d`，均已核对。保留 Beta、Dev 和自动启动选择。

## 试用版 `0f0ecdb5`

Windows 和 WSL 独立 Next 已从 `a5cadb12` 更新到 [`0f0ecdb5`](https://github.com/Drtxdt/Blueberry/commit/0f0ecdb5ec823ad81a278cea79fa9fa38b3c3714)。沿用[已有启动器](#试用和回退)。本机未签名的开发包仍显示 Beta 3，请用 `doctor --json` 的 `build.commit` 核对。[本轮复测](p7-0f0ecdb5.md) · [分组数据](p7-0f0ecdb5.json)

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `2718703DED3713B4919AF38D87DFA2401FC81C9D0FAC650DFA6F70E1D4239249` |
| Windows EXE | `725101F366526A4B93C72AF0BC219A61E7DD25EFFBCAE8A0A0DDC5BE95314587` |
| Linux GNU 压缩包 | `e8fc7fb244fd5cdfc40b0569d41862f5209f48e77018e80511590f8337c52fed` |
| Linux 程序 | `a7c7b26ba4320e3b4f2906dd81594a42edba8bdf57d156d5d91704a6bd7a0a9d` |

- 在 Windows Next 中粘贴 `cargo build --features `，继续输入，按左右键在已有内容中插入中文，再试撤销和长按。菜单应跟随最后一次编辑。按 Ctrl+C 清行即可。
- WSL 运行 `~/.local/opt/blueberry-next/launch-fish`。自动模式逐键显示。手动模式保留 Fish 原生灰字和显式设置，输入 `git sw` 后用 F6 唤起，Esc 关闭，再试 Tab、历史与右方向键。系统缺少 Fish 时启动器自带 3.3.1。性能矩阵另测 4.9.3。
- 两端只更新了独立 Next 程序。配置和启动器摘要不变，Beta、Dev 与自动启动选择保留。Windows 的回退来源为 Next 目录内 `previous-e52a966.exe.bak`，WSL 为 `~/.cache/blueberry-cross/saved-next/6cf10e9db2a3a2f7aa77417a624eea9bec7884b79fb17ab114838a77464540d3`。两份备份都已核对，回退演练在独立测试目录和断网容器内进行。

## 试用版 `a5cadb12`

Windows 和 WSL 的独立 Next 已从 `40652675` 更新到 [`a5cadb12`](https://github.com/Drtxdt/Blueberry/commit/a5cadb125f5b36564340aa6e667319a5dcd0ce72)。继续用[原来的启动器](#试用和回退)。本机使用未签名的开发包，版本字段仍为 Beta 3，请用 `doctor --json` 的 `build.commit` 辨认。[完整复测](p7-a5cadb12.md)保留了两轮 Windows 编辑结果、WSL Fish 的超标和未完成的验收。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `0F706299FD905D24BB4BA5C622A1FA4A3E6F996C73F4FE3623B6B3213CCC5127` |
| Windows EXE | `E52A966F0DF7B7E92DAAFCB861B646FC077EC5EDD4CA548805549513F3311D1A` |
| Linux GNU 压缩包 | `eee5eaccf0dc50b064080b68e570298367af5a06d324acf0ee7edfe5cce9f4b9` |
| Linux 程序 | `6cf10e9db2a3a2f7aa77417a624eea9bec7884b79fb17ab114838a77464540d3` |

- Windows 输入 `git sw`，切换候选后用 Tab 填入。按 Ctrl+C 清行，再测连续中文输入、撤销和自定义按键。此次改动只在一次编辑循环中复用按键解析结果。
- WSL 运行 `~/.local/opt/blueberry-next/launch-fish`。默认逐键显示。若已在独立 Next 的 `[unix]` 设置 `automatic = false`，手动模式保留原生灰字和既有偏好。输入 `git sw`，F6 查看菜单，Esc 收起，再试原生 Tab、历史和右方向键。系统没有 Fish 时可用随附的 3.3.1，性能矩阵另测 4.9.3。
- 两端的备份与现用程序、启动器和配置均已核验，保留 Beta、Dev 和原自动启动选择。Windows 在隔离副本演练了升级与回退。WSL 核对了备份，未实际切回。Windows 回退来源为 Next 目录内的 `previous-76389e5.exe.bak`，WSL 为 `~/.cache/blueberry-cross/saved-next/61c6f8512dc5678c963012e615987916673f5fe35906070e5cc27559d5695a25`。按[回退步骤](#试用和回退)使用下一节的旧程序摘要校验来源，使用本节的程序摘要校验当前安装。

## 试用版 `40652675`

Windows 和 WSL 的独立 Next 已从 `3d7c98cc` 更新到 [`40652675`](https://github.com/Drtxdt/Blueberry/commit/40652675bd3052c9e1ea5ce2c9b4b5ed2a88a3d6)。继续使用[原来的启动器](#试用和回退)。版本字段仍是 Beta 3，核对时看 `doctor --json` 的 `build.commit`。本机使用未签名的开发包。[完整复测与逐题对照](p7-40652675.md)列出了仍超标的 Fish 自动菜单和 Windows Cargo 首项。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `B67C3B699F0DADEA3F3613F1D2ACDDF398C31CEDBFF66F8DE6FDDA4ADBB2F251` |
| Windows EXE | `76389E5704DB40A820DAFE94F0B594A0D9D22CE3348D05E235762C1F8F72C1D8` |
| Linux GNU 压缩包 | `22750437af94cadb47a2ccade432289e280b45371122b76c6a440536f67be14d` |
| Linux 程序 | `61c6f8512dc5678c963012e615987916673f5fe35906070e5cc27559d5695a25` |

- 在 WSL 运行 `~/.local/opt/blueberry-next/launch-fish`。默认逐键提示。仅在独立 Next 的 `[unix]` 设置了 `automatic = false` 时测试手动模式。输入 `git sw`，按 F6 查看分栏候选，Esc 收起，F7 打开工作台。菜单关闭后验证原生 Tab、历史和右方向键接受预测。手动模式遵循 Fish 原来的灰字设置。系统没有 Fish 时，开发启动器可用随附的 3.3.1，报告中的 4.9.3 为单独测试的版本。
- 更新前后已核对两个程序、启动器、配置和备份。Beta、Dev 和已有自动启动选择保留。Windows 回退来源为 Next 目录内的 `previous-02b6a82.exe.bak`，WSL 为 `~/.cache/blueberry-cross/saved-next/a9c7f52c2ee0f9ec9d6971961afea6314ea723393bbdf5259d709040c4dbbecd`。按[下方回退步骤](#试用和回退)使用下一节的旧程序摘要校验来源，使用本节的程序摘要校验当前安装。

## 试用版 `3d7c98cc`

Windows 和 WSL 的独立 Next 已从 `401f6e40` 切换到 [`3d7c98cc`](https://github.com/Drtxdt/Blueberry/commit/3d7c98ccf028c0fc60193b16dd0e41a4684e4e88)。用[原来的启动器](#试用和回退)进入。版本字段仍为 Beta 3，可用 `doctor --json` 的 build.commit 核对。安装来自本机原包，CI 临时合并包另行计量。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `E2108E1D90B8100F1C3BB58AB647A944573277CE1C76DFC2096D7BEF646433FB` |
| Windows EXE | `02B6A8243108FCD3D11292A9A7DDE74CFD3469A5A7A109589174914FBE1139EC` |
| Linux GNU 压缩包 | `4f507e6c5fd7afff7aa2b681d342fae62b894e6877debebd2859dc277593b33d` |
| Linux 程序 | `a9c7f52c2ee0f9ec9d6971961afea6314ea723393bbdf5259d709040c4dbbecd` |

- [本轮实测](p7-3d7c98cc.md)覆盖 Fish 菜单关闭后的连续中断和 ROS 2 慢初始化。手动模式保留原生灰字、Tab 和历史键。启动、WSL Fish 4 首项和 Windows 托管机短测仍有超标，实机输入法待验收。
- 更新前后均核对程序、提交、配置与启动器。Windows 备份为独立 Next 目录内的 `previous-be7f4dc.exe.bak`，WSL 备份为 `~/.cache/blueberry-cross/saved-next/100be7c410d5ff8210f444060c7e76a4c7004b583048eb72a9769409b934ef60`。两个备份均与下一节的旧程序摘要吻合。保留 Beta、Dev、已有配置和自动启动选择。
- 更新后再次验证 WSL 干净 Zsh 32 项和日常 Zsh 20 项。隔离 PATH 中无系统 Fish，使用 Next 启动器选择的私有 Fish 3.3.1 通过 30 项。Fish 4.9.3 由单独的测试目录提供。

## 试用版 `401f6e40`

Windows 与 WSL 独立 Next 已从 `fa33d076` 升级到 `401f6e404815e9413aabeb0e3ffeef47c94c9d52`。用[独立入口](#试用和回退)启动。版本字段仍是 Beta 3，使用 `doctor --json` 的提交和下表摘要核对。安装来源为本地验证过的原包，分别记录 CI 临时合并提交的包。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `3BF0E7F2DC72A8A3962D4FFDD86D73B5DAA44E288C120C5E7D7D14272467DD70` |
| Windows EXE | `BE7F4DC25EBAED90834CC1AD32A1D557673873EFC8F250D7EE739A70548A3863` |
| Linux GNU 压缩包 | `069ffd769637fe41560c7d4bad46db2dd42b766b70dc4f6f215800b043480255` |
| Linux 程序 | `100be7c410d5ff8210f444060c7e76a4c7004b583048eb72a9769409b934ef60` |

- [功能回归](p7-comparison.md)覆盖 Git 分支改名、ROS 2、手动菜单和编辑器按键，更新后两边都核对了已装程序及配置。已安装的 WSL 程序再次通过 Zsh 干净配置 32 项和日常配置 20 项。
- [Windows 本机](p7-windows.md)通过 720 对启动、21,600 次编辑与导航、四方 60 个空闲窗口。托管 Windows 热编辑短测还有四格首项超过 8 ms。[WSL 的 Fish 4 自动模式、原生 Ubuntu 的 PowerShell 自动模式以及独立 Fish 4 作业](p7-performance.md)仍有超标。手动 Fish 保留原生灰字、历史键和 Tab。
- [隔离显示器上的三种终端](p7-desktop.md)均通过。两份原包已绑定新的 12 行桌面验收记录，待作者实测。未见任务仍封存。
- Windows 备份为独立 Next 目录中的 `previous-d34f200.exe.bak`。WSL 备份在 `~/.cache/blueberry-cross/saved-next/` 下，文件名为下表 `fa33d076` 的 Linux 程序摘要。两份备份摘要、两套配置与四个启动器已复核。Beta、Dev 和自动启动选择保持原状。

## 试用版 `fa33d076`

Windows 和 WSL 的独立 Next 当时从 `26d239d1` 升级到 `fa33d076335403cba04bdc9044a33395eb30c5d9`。版本字段仍为 Beta 3，试用时按[独立入口](#试用和回退)启动。使用 `doctor --json` 核对提交。下面是本地构建的摘要，CI 的原包单列。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `A135C68B48FF43FAD1EB37133FE76F46F63E29FDC3E8BAC7BF31A400B22CC3A4` |
| Windows EXE | `D34F2009025A929E566A81B2C5666408677D18F0553922CAFC6F9870B531813F` |
| Linux GNU 压缩包 | `88cd8518561a0d9c5ded03361115a84c4fe823e6e82dd6f0b07361b97142b49d` |
| Linux 程序 | `58b46cf6bd0f686682a254b3cd12bf2ce275b6abe6146c6e30b4e510c1d0389d` |

- Windows 5.1 搭配 PSReadLine 2.0.0 和 2.4.5、7.7 搭配 2.4.5，各 12 项 ConPTY 回归通过。核心 ZIP 核对 28 个文件。
- WSL Ubuntu 22.04.5 用待安装程序和已安装程序分别核对 Zsh 的干净配置 32 项和日常配置 20 项，覆盖 Python、Conda、ROS 2、cd 和 grep。Bash、Fish 3.3.1 和 Fish 4.9.3 用同一份待安装程序各通过 30 项，Linux PowerShell 7.6.6 逐键检查通过。Fish 4 手动模式检查了 F6 返回后的灰字、右箭头接受、显式关闭和原生 Tab。[ROS 2 记录](p7-ros.md)保留 Humble 在节点回填后的一次话题菜单缺失。
- 旧 Windows 程序备份为 `previous-3a6acd7.exe.bak`。旧 WSL 程序位于 `~/.cache/blueberry-cross/saved-next/`，文件名为下表的旧 Linux 程序摘要。已检查两份备份、两套配置、Windows 启动器和 WSL 三个启动器。回退时按[更新与回退说明](../blueberry-next.md)使用前后两版的可执行文件摘要。Beta、Dev 和自动启动选择保持原状。
- 为这两个原包新建的 12 行[桌面验收清单](p7-desktop.md)未签署。性能、桌面实测、独立对照与发布资格各自验收。

## 试用版 `26d239d1`

Windows 和 WSL 的独立 Next 当时使用干净提交 `26d239d1c4751bee4825291b6453a7044449195f`。版本字段仍为 Beta 3，以 `doctor --json` 的构建提交和下表摘要识别程序。两个启动方法见[试用和回退](#试用和回退)。保留原 Next 配置、启动器、Beta、Dev 和自动启动选择。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `57F7CDC5968A90130E2EA981A611022C5AA65953747DAE8D39477C725E0E6D11` |
| Windows EXE | `3A6ACD7440ADB2BEC7CEFE8AAB86C7B661252A49AD986E6E51C093F9889DC53E` |
| Linux GNU 压缩包 | `594ab93e76bd8f301db8be7d6184bbce5400f72ec54aaeb8f7ae599d361b7d83` |
| Linux 程序 | `307c7e9a7c781246111a532b0e84889fa43497297aa612f47c49289e0f8a8b65` |

- PowerShell 目录回填闭合引号，光标留在引号内，能继续选子目录。Windows 5.1 搭配 PSReadLine 2.0.0 和 2.4.5、7.7 搭配 2.4.5 各通过 8 项真实终端检查。[六个已知输入](p7-comparison.md)在 Blueberry 和已配置 PSCompletions 8.0.6 上均全部命中前三并回填正确。
- 本机 PowerShell 7.7.0 搭配 PSReadLine 2.4.5，Ctrl+C、选中项缩放断开、空行历史导航、工具超时各 60 轮通过。Ctrl+C 组含 60 个直接入口和 60 个父 PowerShell 入口。120 份跟踪均记录 9 次编辑器开始，退出码为零。每个会话三次中断外部程序，共 360 次恢复原进程和提示符。保留[云端 7.6.11 的退出](p7-windows.md)，宿主异常仍有可能发生。
- WSL Ubuntu 22.04.5 在更新前和更新后分别用待安装程序和已安装程序验证了 Zsh 干净配置 30 项、日常配置 18 项，以及各自的 Conda 切换和恢复。五个关注项为 Python、Conda、ROS 2、cd、grep。Bash、Zsh 和 Fish 4.9.3 分别用同一程序通过 60 轮 PTY 和 60 轮 tmux，每轮 tmux 另分手动和自动入口。Linux PowerShell 7.6.6 通过逐键测试和 36 次中英文公开回填。
- [ROS 2 三个版本各两轮](p7-ros.md)、[三个虚拟显示器上的图形终端](p7-desktop.md)均通过。GNU 包在临时用户目录通过四种 Shell 的安装、中断、回退、卸载与重装。另对源码版 Next 用两个真实版本在临时 HOME 验证升级、回退及再升级，配置和四个启动器保持不变。
- Windows 回退到 `e6c0d89f` 使用 `previous-4089249.exe.bak`。WSL 备份是 `~/.cache/blueberry-cross/saved-next/` 下以旧 Linux 程序摘要命名的文件。两侧已核对旧备份、新程序、配置及启动器。按[更新和回退说明](../blueberry-next.md)使用下表的旧程序摘要及上表的新程序摘要，勿将压缩包摘要用作程序摘要。保持桌面人工记录和封存题验收独立，性能结果按实际包分别计算。

## 上一轮试用版 `e6c0d89f`

Windows 与 WSL 当时在独立 Next 入口使用本机干净提交 `e6c0d89fc9af99282d8996fdbb3b557c77ff0355` 的程序。版本字段仍为 Beta 3。下文的试用方法和两个启动器保持不变。校验过更新前后的配置、启动器和旧程序备份。Beta 与 Dev 沿用各自目录，未切换自动启动。此包的验收与旧构建分开记录。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `60DCBB5A2B77FBBC1961B12D3945A64CBFDEDE798D8F7F08B9526BDA45777288` |
| Windows EXE | `4089249E5DA8E92C6EA65C31EB461E60DD9019644C6971D1F42330166DF64C56` |
| Linux GNU 压缩包 | `be124d853a042dc6feb03400f91be0af7b27a530bbaee740f96e8b7a1fc1609e` |
| Linux 程序 | `54eb39aaa283faa242198c9c362b38a8f8b8d53572a75d533e979545cb0a6fc8` |

- Unix 未明确指定主题时跟随终端前景色。白底和深底均用粗体表示匹配，选中行单独设前景和背景。可显式选用深色、浅色或高对比度。配置文件中指定的颜色仍优先。Windows 默认配色保持不变。
- WSL 的独立入口通过了 18 个日常任务和 30 个干净配置任务，另有 Conda 切换及恢复。第一次日常检查的 `ros`、`gre` 和 `python -m pip ins` 分别为 9.855、8.402 和 8.961 ms。复测为 4.343、3.417 和 4.584 ms。单次耗时不代替正式分组 P95。第一次干净测试把正常的粗体匹配当成外部插件标记。已改为检查两个零宽标记和完整的菜单高亮顺序，同一程序复测通过。
- 禁网容器内 GNOME Terminal、Konsole 和 kitty 的宽窄窗口、焦点、粘贴、取消和回填通过。WSL 工作区 317 项测试通过，Clippy 无警告。Windows 终端库通过 28 项。三种 ROS 2 发行版各两轮，42 次图观察完成，用时 800–1627 ms。默认不联网，开启[实时发现](p7-ros.md)后可能在同一查询中增加一个临时观察节点。
- 此轮回退目标为下表的 `c446bc64`。Windows 备份为独立目录的 `previous-fb186ac.exe.bak`，WSL 备份为 `~/.cache/blueberry-cross/saved-next/` 下以旧程序 SHA-256 命名的文件。回退前核对原件摘要。桌面清单与包绑定，实际输入法与桌面快捷键仍待人工验收。

## 较早试用版 `c446bc64`

本地开发包来自同一干净提交 `c446bc64f3b96dbaf2e03fad02fcc632ec7d5ba8`。本轮仍用 Beta 3 的版本字段，核对程序请看 `doctor --json` 中的构建提交。试用独立入口，退出后返回原 Shell。旧的 Beta、Dev 和自启配置保持原样。

| 文件 | SHA-256 |
| --- | --- |
| Windows 核心 ZIP | `058076F2224FAEBDEDA3E93D9FA14656064F266253AEAFF58B512CC18C9478D7` |
| Windows EXE | `FB186AC9D194D20D50A39A1A0F62772F8387E890D3AFB6F0D5BAD2C0C2D73B03` |
| Linux GNU 压缩包 | `aa02025cdb95db3bc5787f1355edd2f7920fc8329d7b26fdc1f3531b07900013` |
| Linux 程序 | `350b0db29866d2511103df6dd727e42f043f2166c59dbbe89d480cda5a0120e3` |

## 试用和回退

已有 Windows 独立 Next 的机器运行 `& "$env:LOCALAPPDATA\Blueberry-Next\Blueberry-Next.cmd"`。开发用 WSL 独立版从 `~/.local/opt/blueberry-next/launch-zsh` 进入，另有 Bash 和 Fish 启动器。新机器按[打包版安装说明](../linux-package.md)操作。

1. 输入 `git sw`，查看分栏菜单。上下移动时检查高亮、右栏说明和页码是否同步。Tab 填入，Ctrl+C 取消。确认回到本行后再测试下一项。
2. 在已激活相应环境的 Zsh 逐项输入 `py`、`cond`、`ros`、`cd ./`、`grep --ig`。切换 Conda 环境、目录和 ROS 工作区，验证列表跟随变化。缺少工具时保留未安装的事实。
3. 在临时 Git 仓库改变分支名，再次输入相同前缀。检查旧名称消失，Tab 填入当前名称。测试含空格的中文路径时，检查原行两侧文本和光标，保留引号。
4. Windows 开发版由[更新脚本](../../scripts/update-next.ps1)先保存旧程序，恢复时以备份为来源并分别提供两个 SHA-256。WSL 开发版[使用更新脚本](../../scripts/update-next.py)在切换前核验两个程序与配置。旧程序按摘要保存在私有备份目录，恢复时只替换独立程序。两侧分别校验了旧版备份、新版程序和原配置及启动器。

## 早期开发包验证覆盖

- [Zsh 程序](../../scripts/test-zsh-ide.py)验证旧高亮清理、外部插件、Tab、中文和分支改名。Ubuntu 22.04、24.04、Debian 13 和 Arch 的隔离回归都验证了名称变更及子目录切换。本包在 WSL 运行日常和干净配置的完整测试，并通过三个 Xvfb 终端的焦点、尺寸和编辑检查。
- 同一个 GNU 包在临时用户目录通过四个 Shell 的安装、升级中断、回退、卸载和重装。WSL 运行 Rust 工作区测试和严格 Clippy。自动功能测试与[性能记录](p7-performance.md)、[按键对照](p7-comparison.md)分列。
- 用 [ROS 2 矩阵](../../scripts/test-ros2-matrix.sh)在各自断网的容器内跑两轮。原生 CLI 和监听者确认发布者后才验证 Blueberry。Humble、Jazzy、Lyrical 均通过两轮，原生发现分别耗时 1256/1172、1252/1191、1296/1203 ms。Jazzy 和 Lyrical 仅在隔离测试内使用本机环回地址。日常实时发现仍需显式开启。

## Windows 启动复测

在 Windows 上先准备两份原版 PSReadLine。用 [measure-local-startup.py](../../scripts/measure-local-startup.py) 指定绝对路径或仓库内路径。每组单独创建临时用户目录，先核对 PowerShell 报告的真实配置文件位置，再允许在新目录中准备测试配置。原生组使用原版 DLL。私有模块单独存放，只有自动启动候选进程获得其搜索路径。对每份结果核对两侧 DLL 摘要、版本、缓存和原始计时。

```powershell
python -B scripts/measure-local-startup.py --exe $exe --sha256 $exeHash --commit $commit `
  --ps51 $windowsPowerShell --ps7 $pwsh --original200 $manifest200 --original245 $manifest245 `
  --output $newDirectory
```

两批均为三个编辑器组合、独立与自动入口、冷与热缓存各 30 对。正式收集使用[串行协调器](../benchmark-artifacts.md)，检查 `entries.json` 的完整性、逐组结果和失败列表。完整采集与性能通过分别记录。

首次试跑的 PowerShell 7 原生组意外加载了临时用户模块目录下的私有 DLL，该组作废。调整模块路径后，三个组合、两种入口、两种缓存均检查到不同且正确的 DLL。另一次空闲采集在准备阶段因临时目录没有 Documents 而中止。新批次先建立 Documents 并重新核对配置路径。两项异常均保留在本机。

## 桌面验收

以证据对应的两个原包和提交生成新清单。替换包后须重新生成。原始记录保存在本机，公开时只分享脱敏汇总。

```powershell
python -B scripts/desktop-acceptance.py prepare $zip $tar $commit $newWorksheet
python -B scripts/desktop-acceptance.py check $zip $tar $commit $newWorksheet
```

Windows Terminal、VS Code、Remote WSL、GNOME Terminal、Konsole 和 kitty 分别记录干净配置和日常配置。实际输入法组词、选区、中文粘贴、焦点、缩放、快捷键和光标由操作者逐项确认。未测项保留空值，发现问题标为失败。自动 PTY 和隔离 X11 截图无法确认桌面输入法候选窗的位置。主分支和公开发布分别等待作者确认。
