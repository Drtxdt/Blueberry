# 第五阶段 · 工作台、常用工具和真实输入

## 试用

WSL 里打开 `~/.local/opt/blueberry-next/launch-zsh`，用日常环境输入 `python3 -m pip install --req`、`conda env export --from`、`ls --sort=ext` 或 `grep --color=au`。Tab 只填入候选。项目脚本不会因为输入这些字符被导入或执行。Python 模块发现按 `-I`、`-E`、`-P`、`-S` 调整扫描范围，仍然是文件系统近似，无法解析任意自定义导入器。参考 [Python 命令行选项](https://docs.python.org/3/using/cmdline.html)。

F7 输入 `yxjd`，按 Tab 选“运行 ROS 2 节点”。表单上方显示当前字段和进度，右栏随选择更新。先选包，再选可执行程序，Shift+Tab 返回。需要已加载的工作区。换包后程序列表重新读取。另有 `yxqdwj`、`ckjk`、`dchj` 和 `ckhjb`，见[工作台用法](../blueberry-next.md#中文工作台)。Esc 可在中途保留原始命令。表单内 Enter 完成后只修改输入行，再次按 Enter 可能执行命令。

本机 Linux x64 release 取自 `7697da3e28cc530cd5dedc34a5610f95ba101078`，SHA-256 为 `57fb3fc9961d778b380793cac4021040a8d12d580e6b1b56a5620b00a9aebdd0`，内部版本仍为 beta.3。WSL Next 升级时核对三个启动器和配置未变，保留上一版 `e1447da4423bc82537bc6cd380ef701d0cea22af0a4961bc7913e2ed5f70563e`。按[回退步骤](p2-unix.md#回退)将上述两个摘要用于 `current` 和 `old`。未改动系统模块、Shell 启动脚本、Beta、Dev 或 ROS 实时发现开关。

## 验证范围

- [已有固定题](../../tests/fixtures/completion-quality.txt)与[新增任务](../../tests/fixtures/modules-quality.txt)分别检查前三和回填。PowerShell 五个原有类别各 50/50，路径 50/50。模块、Conda、ROS 2 各 20 个输入，再测试光标右侧有字符和后续管道，各 40/40。Bash、Zsh、Fish 新增三类各 20/20，逐题比较中文前缀、目标和重定向。Unix 另测多次指定模式、通配符、可选值、引号和参数边界。
- Linux Clippy 及选定工作区回归 283 项通过。Windows 对应测试 347 项通过、3 项忽略。涵盖 [离线包校验和升级失败后还原](../../tests/spec_sdk.rs)、[本地报错解释](../../tests/quick_fix.rs)和[命令编辑](../../tests/command_edit.rs)。Windows 私有编辑器 v1.8 在本轮开发中用 PowerShell 5.1 与 PSReadLine 2.0.0、2.4.5 以及 PowerShell 7 与 2.4.5 分别通过 57 项直接控制台测试、忽略 7 项。此项早于最后的 GNU 选项和向导改动。
- Ubuntu 22.04 WSL 中，候选文件在隔离 Zsh、Bash、Fish 3.3.1、Fish 4.9.3 分别完成 30 个任务，作者日常 Zsh 完成 18 个任务及 Conda 环境切换和恢复。安装后的 Zsh 另测一次。[逐次可见时间](p5-editor.json)保留全部单次读数，仅用于排查。日常环境仍出现超过 8 ms 的样本。
- [四个编辑器的界面检查](../../scripts/test-ide-locales.py)覆盖中英文和说明开关的 16 种组合。每组核对三次普通菜单，包括删除整个 Conda 环境的警告，另测原生 Tab 补全、ROS 2 两步表单、回退一步、取消后原行不变。Fish 自带的灰色建议可能先显示，通过原生缓冲区区分建议和已插入的文字。
- Linux pwsh 7.6.6 在 WSL、断网 Ubuntu 24.04 与 Debian 13 通过[实际编辑器验证](../../scripts/test-pwsh-ide.py)。旧版在滚屏时会重新进入 Console 读取，连续约 22 次编辑后菜单消失。修复后用 34 次连续编辑覆盖屏幕底部，逐次核对可见行及 UTF-16 光标。独立排查复现脚本连续 55 次成功。

## 覆盖口径

空用户规格目录下运行 `blueberry specs list --json`，按 `source == "builtin"` 统计 238 个根、1,717 个上下文。另有 556 个未被覆盖的 Fig 根和 10 个离线补充根。别名及 160 个向导不计入根数。个人历史和主动查询 ROS 图均默认关闭。

| 位置 | Bash 离线查询 `--` 返回的候选数 | 动态值实测 |
| --- | ---: | --- |
| `python3` | 2 | `python -m` 查找已安装的可运行模块，`python -m pip show` 读取包元数据 |
| `conda env update` | 7 | 按指定环境名或前缀选择，未知目标不会显示当前环境的包 |
| GNU `grep` | 45 | 识别何处开始填写文件，支持 `-f` 和 `--exclude-from` |
| GNU `ls` | 15 | 目录和文件，补全排序、时间、颜色选项值 |

表中数字只表示对应位置的候选，不代表所有短选项或互斥组合。ROS 2 的本地和实时数据另见[第四阶段](p4-ros2.md)。菜单未接管时运行 Shell 本身的 Tab 补全，在四个编辑器分别用隔离的自定义候选验证。未把终端任意脚本放进逐键请求。

## PSCompletions 同题复核

在断网 Ubuntu 24.04 容器里运行 [PSCompletions 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6) 的 Linux x64 组件及其原版桥接。采用配置好的 `python3`（含 `python`）、`pip`、`conda`、`grep@GNU`、`ls@GNU`。目录中有 866 条记录。采集器要求包的更新标识和已安装别名与目录一致。两边各用自己的手动入口，Blueberry 使用 F6，PSCompletions 使用 Tab。读取初始可见项，用实际编辑行检查回填。若一个候选直接写入，只计正确回填，不虚构排名。

每个 Shell 有 28 个已知输入，每种语言两轮，交换工具顺序。下面每格依次为前三命中、正确回填，分母均为 112。两种工具只在此题集上对照。遗漏初始可见项不能推论某个工具完全不支持命令。

| Shell | Blueberry `9f9005e` | Blueberry `7697da3` | PSCompletions 8.0.6，两次相同 |
| --- | ---: | ---: | ---: |
| Bash | 108 / 108 | 112 / 112 | 76 / 80 |
| Zsh | 108 / 108 | 112 / 112 | 76 / 80 |
| Fish 4.9.3 | 108 / 108 | 112 / 112 | 76 / 80 |

第一轮 Blueberry 漏掉 `ls --gro`，随后补上 GNU 目录排序。PSCompletions 的 8 个漏项分布于解释器嵌套命令和 Conda 选项。[原始输入、名次、成功缓冲区和文件摘要](p5-workflows.json)可用 `python3 -B docs/validation/audit-workflows.py` 离线复算。只保存测试合成数据。对照题均已参与开发，本次没有开启第七阶段的封存题或比较正式延迟。

```bash
# 使用隔离安装的对照目录，Fish 需 4.x。每次使用新的输出文件名。
for shell in bash zsh fish; do
  python3 -B scripts/compare-bash.py ./target/release/blueberry "$peer" \
    "after-$shell.json" --suite workflows --shell "$shell"
done
# 在前一构建上以 before 为前缀重复上述步骤后，核对两批原始数据。
python3 -B docs/validation/audit-workflows.py --collect before after --report local.json
```

## 性能仍待验收

Linux pwsh 的独立试验文件 `696cbc139fddbb693d3691fbf73d6598f2bee4d8f3a0ce5174b0fd9ca26ae506` 修复了初始 PATH 导致的热索引误写和滚动卡死。用 [benchmark-unix.py](../../scripts/benchmark-unix.py) 分别传入 `pwsh-auto` 和 `pwsh`，每个缓存状态 10 对启动、每个场景 30 次、1 个 30 秒空闲窗口。自动入口冷 / 热最高场景首项 P95 为 2.784 / 3.554 ms，导航为 1.303 / 3.006 ms。空闲单核 CPU 约 0.633% / 0.933%，超过 0.5%。手动入口首项最高达 46.541 ms。保留这些失败。

另测停止键入后的线程开销，原生和增强会话都观察到 .NET 分层编译线程活动。试验性关闭 PGO 仍有空闲超标，关闭分层编译也出现热启动增量 72.43 ms，产品没有更改这些设置。Fish 3 的长输入延迟也待解决。完整性能、真实桌面、盲测、竞品计时、安装升级及正式包验收仍待完成。
