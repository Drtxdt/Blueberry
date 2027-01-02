# P7 第一轮参数补全修复

[两端冻结包与第一套任务](p7-holdout-57070c66.md) · [中文试用示例](../command-intelligence.md) · [English examples](../command-intelligence.en.md)

## 编辑规则

- 解释器选项和模块参数分开处理。支持 `python -m`、`python3 -m`、紧贴模块名的 `-m`，以及前置的 `-X`、`-W` 等。识别脚本、`-c` 或 `--` 后停止委托。收录 10 个标准库模块及 unittest 的 discover 子命令。pip、pytest 和 ruff 共用各自的命令规格。
- 选项按子命令组织。相同定义共享只读数据，修改帮助时只复制被修改的定义。展示与前缀匹配的别名，重复检查和历史仍用同一标识。Git、Conda、pip、GNU 工具等在内置规格中定义，逐键匹配无需执行这些工具。
- 保留选项之间的依赖和冲突。前缀能唯一确定受限参数时显示用法。对有歧义的前缀保留合法选项。

## PowerShell 离线参数表

[导出脚本](../../scripts/export-powershell-parameters.ps1)在独立的无配置进程中读取随 PowerShell 分发的模块。表里保留命令名、类型、静态参数名、类型、参数集位掩码和别名。公共参数折叠为 `*`，PowerShell 7 表含 ProgressAction。参数数按命令逐一展开公共参数计，别名不另算。三个快照彼此重叠，不能相加用于市场比较。

| 节点 | 采集版本 | 带参数的命令 | 展开参数 |
| --- | --- | ---: | ---: |
| [Windows PowerShell](../../specs/powershell/windows-5.1.tsv) | 5.1.26100.10248 | 283 | 5,245 |
| [Windows pwsh](../../specs/powershell/windows-7.tsv) | 7.7.0 | 262 | 5,221 |
| [Linux pwsh](../../specs/powershell/linux-7.tsv) | 7.6.6 | 222 | 4,391 |

在各自平台执行，输出到新的临时文件，确认摘要和差异后再更新快照。同一环境二次导出的三个文件分别逐字节一致。

```powershell
powershell.exe -NoProfile -NonInteractive -File scripts/export-powershell-parameters.ps1 -OutputFile ./windows-5.1.tsv
pwsh.exe -NoProfile -NonInteractive -File scripts/export-powershell-parameters.ps1 -OutputFile ./windows-7.tsv
```

```sh
pwsh -NoProfile -NonInteractive -File scripts/export-powershell-parameters.ps1 -OutputFile ./linux-7.tsv
```

[参数解析](../../src/powershell_parameters.rs)按平台和 Shell 选表，识别会话中的命令别名、已有参数的缩写、冒号值与参数集。内置说明优先，其余按参数语义或类型提供中英文简述。保留用户规格，遇到已知类型不同的同名命令时跳过签名扩展。尚不能可靠区分同名同类型的函数覆盖，也不推断第三方模块、动态参数或每个小版本的差异。

## 开发回放

用 Windows 和 WSL 的调试构建运行 `blueberry complete --shell <shell> --stdin --cursor <byte-offset> --json`。逐题传入第一套已揭晓的共同任务，使用临时目录、空 PATH、关闭动态查询，建立已审定的测试子目录。检查标签，在返回的字节范围内替换原行，核对完整结果和保留的后文。下表计数表示候选中存在可接受的编辑，未经终端按键、绘制和实际回读。已用于开发的任务不能再充当独立验证。

| 平台与模式 | 共同题 | 正确候选在前三 | 列表内可正确回填 |
| --- | ---: | ---: | ---: |
| Windows PowerShell 5.1 | 50 | 47 | 49 |
| Windows pwsh | 60 | 57 | 59 |
| WSL Bash、Zsh 和 Fish，各自 | 60 | 57 | 59 |
| WSL pwsh | 76 | 73 | 75 |

四种环境有相同的三处差距。`git merge --n` 的目标在第六，`conda install --n` 的目标在第五。两者都匹配多个有效选项。`git restore --pathspec-fi` 所要求的 NUL 分隔符需先提供路径文件，保留依赖检查和完整用法提示。这道题仍按原口径计为未命中。

## 构建复核

WSL 在不同源码副本共用目标目录时曾复用另一份项目的旧英文词表，导致两项翻译测试失败。全新构建通过。将四份界面和说明词表迁入 [terminal 包](../../crates/terminal/locales)后，在两个临时源码副本间交替更新旧版和新版词表，四次共用缓存的构建都嵌入了对应内容。对外发布仍需从冻结提交构建并复核实际包。

Windows 的库、终端、CLI、命令编辑、规格和 Unix 质量回归共 277 项通过、3 项忽略。WSL 的库、终端、CLI 和 Unix 质量回归共 200 项通过。两边均通过严格 Clippy，仓库格式检查通过。Windows 的 Python 回归共 229 项，其中 30 项跳过。跨组计分测试只使用合成输入。这些检查不替代新原包的逐键和性能复测。
