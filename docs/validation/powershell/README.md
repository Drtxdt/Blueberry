# Blueberry Next · PowerShell 同题实测

本目录保存开发提交 `1cfdfc2` 的真实 ConPTY 对照结果和复算脚本。没有打包第三方可执行文件、命令包内容、个人命令历史或外部服务凭据。

## 看结果

每种 Shell 有 79 道独立题，中英文各测两轮。第二轮交换两种工具的测试顺序。共 316 次观察，其中 75 道是已见的命令补全回归题，4 道是 PowerShell 请求参数题。两代 PowerShell 使用的是同一批题。

| 入口 | 工具 | 正确回填 | 前三命中 | 成功项平均操作键数 |
|---|---|---:|---:|---:|
| 5.1 / PSReadLine 2.0.0 | Blueberry Next | 316/316 | 316/316 | 1.08 |
| 5.1 / PSReadLine 2.0.0 | PSCompletions | 312/316 | 308/316 | 2.33 |
| 7.6.10 / PSReadLine 2.4.5 | Blueberry Next | 316/316 | 316/316 | 1.08 |
| 7.6.10 / PSReadLine 2.4.5 | PSCompletions | 312/316 | 308/316 | 2.33 |

- 结果只描述这些输入。对方在 `docker run --na` 的初始可见区中未显示目标，在 `npm ins` 下把目标排在第六。测试没有遍历屏幕以外的其他候选。
- 两边均使用 `curl.exe`，避免 Windows PowerShell 5.1 的内置 `curl` 别名改变命令语义。原版测试也揭示了 Blueberry 错误地把显式可执行文件当成同名别名的问题，已修复。
- 键数包括触发菜单、选择、接受。Blueberry 自动触发，对照工具用 Tab。排除共同输入的前缀和检查按键。此测试只计算可见结果和按键，未用画面轮询速度估计延迟。
- 控制台分辨率为 120 × 30。输入后读取完整菜单，执行选择，然后用测试用 F10 读取 PSReadLine 缓冲区。对照工具可将 `-Headers` 显示为 `Headers`，最终验证仍要求连字符。PowerShell 方法名忽略大小写。确认只写编辑行，普通回车在夹具中被绑定为撤销当前行。
- 初期采样曾读取部分帧并误判 PowerShell 参数的显示形式。已按完整渲染帧重新采集两边所有记录。当前目录仅含修正后的 16 份记录。

## 离线复算

使用 Python 3.10 或更高版本，在本目录运行以下命令。保持断言启用。

```powershell
python -B .\audit.py
```

脚本会比对输入、目标、排名、实际编辑行、文件数、显示顺序及构建摘要的一致性。原始合成数据保存在 [observations](observations)，测试题保存在 [questions.json](questions.json)。

## 重新采集

使用隔离的 Windows x64 测试账户。需要 pywinpty 2.0.15、pyte 0.8.2 和对应版本的 PowerShell。在仓库根目录运行 `cargo build --locked --release --bin blueberry`，准备开发提交的 Release 二进制及 [PowerShell Gallery 的 PSCompletions 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6)。官方 nupkg 的实测 SHA-256 为 `2B5D1FC3C12C0951917A01082A8860ADB79F2CF9534E7BF7ACAB26B0D9DC8858`。先验证来源与摘要，解压到单独目录。

使用[同题对照说明](https://github.com/Drtxdt/Blueberry/blob/1cfdfc29d46b80fab9fd9d4667dc012c6641b3ac/docs/validation/bash-paired.md)中的隔离方式准备原版的 13 份命令包。只提供对应的 `settings.json` 和 `completions` 子目录。第三方规格可能带脚本，避免使用个人数据或其他来源的文件。在线包会更新，若 [67 份文件摘要](packages.json) 不一致，复测脚本会停止，原始记录仍可离线复算。执行一次采集需要一个新的输出目录。以下示例从本说明所在目录运行。建议将第三方文件和结果放在仓库外的测试目录，按实际位置调整命令路径。

```powershell
python -B .\compare-powershell.py --shell (Get-Command pwsh.exe).Source --blueberry ..\..\..\target\release\blueberry.exe --module "$env:TEMP\peer\module" --data "$env:TEMP\peer\fixture" --out "$env:TEMP\peer\results-7"
python -B .\audit.py "$env:TEMP\peer\results-7"
```

更换为 Windows PowerShell 5.1 时，指定 `$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe` 和另一份新的输出目录。脚本不会写入 Shell 启动文件。
