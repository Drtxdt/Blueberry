# Blueberry Next · PowerShell 同题实测

本目录保存开发提交 `18f1fab` 的真实 ConPTY 对照结果和复算脚本。没有打包第三方可执行文件、命令包内容、个人命令历史或外部服务凭据。

## 看结果

每种 Shell 有 79 道独立题，中英文各测两轮。第二轮交换两种工具的测试顺序。共 316 次观察，其中 75 道是已见的命令补全回归题，4 道是 PowerShell 请求参数题。两代 PowerShell 使用的是同一批题。

| 入口 | 工具 | 正确回填 | 前三命中 | 成功项平均操作键数 |
|---|---|---:|---:|---:|
| 5.1 / PSReadLine 2.0.0 | Blueberry Next | 316/316 | 316/316 | 1.08 |
| 5.1 / PSReadLine 2.0.0 | PSCompletions | 312/316 | 308/316 | 2.33 |
| 7.6.10 / PSReadLine 2.4.5 | Blueberry Next | 316/316 | 316/316 | 1.08 |
| 7.6.10 / PSReadLine 2.4.5 | PSCompletions | 312/316 | 308/316 | 2.33 |

- 结果只描述这些输入。对方在 `docker run --na` 的初始可见区中未显示目标，在 `npm ins` 下把目标排在第六。测试没有遍历屏幕以外的其他候选。
- [此前 `d5383d8` 的复算记录](https://github.com/Drtxdt/Blueberry/tree/d330357c50a5228dad06895885cc172119a8a4f8/docs/validation/powershell)中，7.6.10 的首轮中文组曾有一次 `uv ru` 在观察期内未读到对照工具的候选。该次计入旧表的未命中，PowerShell 7 的旧记录为 311/316 次正确回填、307/316 次前三命中。该次原因尚未确定。
- 两边均使用 `curl.exe`，避免 Windows PowerShell 5.1 的内置 `curl` 别名改变命令语义。原版测试也揭示了 Blueberry 错误地把显式可执行文件当成同名别名的问题，已修复。
- 键数包括触发菜单、选择、接受。Blueberry 自动触发，对照工具用 Tab。排除共同输入的前缀和检查按键。此测试只计算可见结果和按键，未用画面轮询速度估计延迟。
- 控制台分辨率为 120 × 30。输入后读取完整菜单，执行选择，然后用测试用 F10 读取 PSReadLine 缓冲区。对照工具可将 `-Headers` 显示为 `Headers`，最终验证仍要求连字符。PowerShell 方法名忽略大小写。确认只写编辑行，普通回车在夹具中被绑定为撤销当前行。
- 早期采样曾读取部分帧并误判参数的显示形式。Blueberry 按帧尾读取，PSCompletions 按屏幕稳定状态读取。两边都从独立的 ConPTY 获取原始字节，用同一读屏程序解码和检查实际输入。

## 读屏回归

旧的 pywinpty 采集在一次 PowerShell 7 复测中把 `git diff --sta` 的第二项误读为第一项，导致一次实际误填，记录为 315/316。用三条 Git 输入重复 60 轮时，旧采集有 9 轮读错排名。在 4096 字节边界拆开菜单边框或选中箭头可复现替代字符。旧版 [1cfdfc2 记录](https://github.com/Drtxdt/Blueberry/tree/abe1033a67e9218bed04ac0b644804accc9db116/docs/validation/powershell/observations)仍可独立复算。

当前中转程序原样转发字节，Python 按流解码，遇到损坏的 UTF-8 或替代字符就中止。局部重绘覆盖中文宽字时，如果只剩下第二格占位符，读屏将它保留为一个空格。三条 Git 输入的 60 轮复查全部正确回填。上述诊断不计入同题表。

## 离线复算

使用 Python 3.10 或更高版本，在本目录运行以下命令。保持断言启用。

```powershell
python -B .\audit.py
```

脚本会比对输入、目标、排名、实际编辑行、文件数、显示顺序及构建摘要的一致性。[固定的程序摘要](study_builds.py)同时用于采集和复核 PSCompletions。每项实验中，两边的中转程序摘要也必须相同。默认复核仓库中的两代 PowerShell，计时与读屏记录须使用同一对工具构建。传入自采目录时可单独复核一种 Shell。旧版无此字段的整组记录仍可复算，禁止与新版记录混合。原始合成数据保存在 [observations](observations)，测试题保存在 [questions.json](questions.json)。

## 重新采集

使用隔离的 Windows x64 测试账户。需要 Python、pyte 0.8.2（含 wcwidth 依赖）和对应版本的 PowerShell。依照[仓库构建说明](../../../README.md)准备私有编辑器、ConPTY 和待测 Release 程序。再在当前分支根目录用 `cargo build --locked --example paired_conpty` 构建中转程序。如自定义了目标目录，采集时用 `--relay` 指定对应 EXE。准备 [PowerShell Gallery 的 PSCompletions 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6)。官方 nupkg 的实测 SHA-256 为 `2B5D1FC3C12C0951917A01082A8860ADB79F2CF9534E7BF7ACAB26B0D9DC8858`。先验证来源与摘要，解压到单独目录。

使用[同题对照说明](https://github.com/Drtxdt/Blueberry/blob/1cfdfc29d46b80fab9fd9d4667dc012c6641b3ac/docs/validation/bash-paired.md)中的隔离方式准备原版的 13 份命令包。只提供对应的 `settings.json` 和 `completions` 子目录。第三方规格可能带脚本，避免使用个人数据或其他来源的文件。在线包会更新，若 [67 份文件摘要](packages.json) 不一致，复测脚本会停止，原始记录仍可离线复算。执行一次采集需要一个新的输出目录。以下示例从本说明所在目录运行。建议将第三方文件和结果放在仓库外的测试目录，按实际位置调整命令路径。

```powershell
python -B .\compare-powershell.py --shell (Get-Command pwsh.exe).Source --blueberry ..\..\..\target\release\blueberry.exe --module "$env:TEMP\peer\module" --data "$env:TEMP\peer\fixture" --out "$env:TEMP\peer\results-7"
python -B .\audit.py "$env:TEMP\peer\results-7"
```

更换为 Windows PowerShell 5.1 时，指定 `$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe` 和另一份新的输出目录。脚本不会写入 Shell 启动文件。

## 共同首项的速度对照

从 1cfdfc2 的 79 题中预先选定 56 题。两种工具在两代 Shell、中英文、两种测试顺序里都曾把目标排在第一，且目标需要实际修改输入。[脚本](paired_timing.py)固定题号和内容摘要，后来的未命中不会改变分母。每组先用 `git sw` 预热一次，另外计 56 次。正反顺序各一次，每种语言各两轮。

| 入口 | 工具 | 已核实回填 | 首项 P50 / P95 (ms) | 从输入到回填 P50 / P95 (ms) |
|---|---|---:|---:|---:|
| 5.1 | Blueberry Next | 224/224 | 4.15 / 9.10 | 5.65 / 11.13 |
| 5.1 | PSCompletions | 224/224 | 158.53 / 212.18 | 189.92 / 241.04 |
| 7.6.10 | Blueberry Next | 224/224 | 3.72 / 8.85 | 5.30 / 10.98 |
| 7.6.10 | PSCompletions | 224/224 | 61.13 / 97.67 | 156.27 / 207.06 |

两代 PowerShell 的同题首项 P95 分别为 9.10 和 8.85 ms，均超过 8 ms。该项覆盖不同命令长度和子命令，保留本次偏慢的观察值。六场景热补全使用独立的固定输入与样本量，见[验收口径](../next.md)。

[接收程序](../../../examples/paired_latency.rs)在发送整段前缀前开始计时。PSCompletions 一起发送触发键 Tab。收到确认完整前缀和首项的终端输出后，立即发送相应的接受键。看见回填文本后再用 F10 检查实际编辑行。两边都用同一 Rust 接收线程的到达时间。这个实验只覆盖这台机器上已知成功的短输入，未计入阅读时间或屏幕像素刷新，不能代替六场景的性能门槛。

[原始记录](timings)每份第一行为预热，后续依题号排序。每行按顺序保存回填是否正确、首项到达耗时、回填到达耗时、接受按键到回填耗时。离线执行 `python -B .\paired_timing.py` 复算。任一正式样本未能确认时保留记录，不报告该组延迟分位数。

重新采样时，在仓库根目录执行 `cargo build --locked --release --example paired_latency`。沿用上面的采集命令，增加 `--timing`，并给 `--out` 一个全新的目录。用 `python -B .\paired_timing.py <结果目录>` 复算。
