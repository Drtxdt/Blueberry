# 逐键与手动补全对照

以下是已知任务的开发记录。独立题集仍封存。各次报告分别对应当时的构建、断网容器、配置和题目，不能据此宣称其他终端、工作流或正式包全面领先。

## `401f6e40` 的原包回归

从干净提交构建的[Windows 与 Linux 原包](p7-next.md)分别核对过核心 ZIP 的全部 28 个文件和 GNU 包的两次逐字节打包结果。所有编辑器回归均使用原包内的程序。

- Windows PowerShell 5.1 搭配 PSReadLine 2.0.0 和 2.4.5、PowerShell 7.7 搭配 2.4.5 各通过 14 项 ConPTY 检查，包括原版编辑器对照、停顿后连续输入、窗口缩放、外部输出、路径选择和回填。每组有两项需要历史观测组件的本机检查跳过。[主 CI](https://github.com/Drtxdt/Blueberry/actions/runs/50900479332)的四组终端耐久检查各 60 轮通过。
- WSL Ubuntu 22.04.5 的 Zsh 干净配置 32 项、日常配置 20 项在安装前后各通过一次。覆盖 Python、Conda、ROS 2、cd、grep 和[独立 Git 目录中分支改名](p7-zsh.md)。Bash、Fish 3.3.1 和 4.9.3 各 30 项通过，Linux PowerShell 7.6.6 逐键回归通过。Fish 4 的手动模式验证了原生预测、右箭头接受、显式关闭与原生 Tab。
- [ROS 2](p7-ros.md)在隔离的 Humble、Jazzy、Lyrical 镜像中均通过，本轮 [CI 的图发现作业](https://github.com/Drtxdt/Blueberry/actions/runs/50900479332/job/157120100686)也通过。

## `e84e633d` 的原包回归

本机从干净提交 `e84e633d77e18bf85d50a5af5eb51f06fffe2e21` 构建。Windows 核心 ZIP 的 SHA-256 为 `73F68753FD10EAD40943301F816F9C7E0BB94C6F001580FE28884E06D1D66377`，程序为 `E0B77A1F084E20EAC09DC03CECA6E6DA3C174AD6D962277BA2BBAA9C86392D96`。28 个文件与清单一致。Linux x86_64 GNU 两次打包结果相同，压缩包为 `aaeae914dcb0c7c5b184bdcfe36bd361eea77e85719b79bd464e4de123f437c4`，程序为 `c4f6625315ae688721955a67a004814719e5b34b59fa5b9e9627a05507533100`。

- Windows PowerShell 5.1 配 2.0.0、2.4.5 及 PowerShell 7.7.0 配 2.4.5 分别通过 12 项 ConPTY 检查。另有需要专用历史观测组件的检查未在本机执行。两种 5.1 配置的[新旧交叉测量](p7-windows.md)独立记录。
- WSL Ubuntu 22.04.5 的 Zsh 干净、日常配置分别记录 32、20 项。Bash、Fish 3.3.1 和 4.9.3 各通过 30 项。PowerShell 7.6.6 的菜单和三种 ROS 2 镜像的图测试均通过。后续增加的[独立 Git 目录回归](p7-zsh.md)在该版本失败，托管 CI 另有 [Jazzy 缺项](p7-ros.md)和 [Linux PowerShell 启动超时](p7-performance.md)。

## `e8166c17` 的原包回归

本机从干净提交 `e8166c17c35741fd3bb67c1aeb355ddb73a278ca` 构建。Windows 核心 ZIP 的 SHA-256 为 `B13F43F3C32E0312B617F73B5B8133A3041985591F7D310ED8FF56F4A9264ABC`，程序为 `D2C55435D2DC5EFF153562B54130015DEA6A170B77BADDCD53D6ED0E264878D5`。已对照清单核验 28 个文件。Linux x86_64 GNU 压缩包为 `2bf866b3a1f586c6b4ae93a23d87db8aee8dd5b3f32c3aac9e8669dd843aee6b`，程序为 `40837b13b9d52dcc7bd4e52a36b9910f26122d22b9b1f086a08d4628c1645fe5`。临时合并的 CI 产物另行核验。

- 在 Windows PowerShell 5.1 配 PSReadLine 2.0.0、2.4.5 及 PowerShell 7.7.0 配 2.4.5 上，各通过 12 项 ConPTY 检查，包括真彩色提示符、中文折行、光标后文本、缩放、撤销和连续按键。调度脚本预期 11 项，实际还匹配了真彩色用例。逐项检查三份测试报告，36 项均成功。
- WSL Ubuntu 22.04.5 的 Zsh 干净与日常配置分别记录 32 和 20 项，包含 Conda 环境切换和恢复。Bash、Fish 3.3.1 和 4.9.3 各通过 30 项，Linux PowerShell 7.6.6 菜单检查通过。另测了[更新 PATH 后的首个菜单](p7-performance.md)和[ROS 2 图查询](p7-ros.md)。以上回归与人工桌面验收、独立对照分开。

## `8d656ea7` 的原包回归

两份包都来自 `8d656ea7d2014bab931facc2925599b53927459c` 的干净源码。Windows 核心 ZIP 的 SHA-256 为 `CED5A564FA547C07F543FD1319ED37A7F303CC33A29DDC085BA9FBCA1335F625`，程序为 `F799D28F467BF805E55E95ABA307C2048DE13F1A065160553CDDFEA2F9374C34`。Linux x86_64 GNU 压缩包为 `7976fd5be773115855e31605b2f62defaaaa007227009d739b2828fcf2f0010a`，程序为 `f171d8bddcef59829b0e5a83f01502ccfce8b6c401a59f6aecea74f56fda829d`。

- Windows 5.1 搭配 PSReadLine 2.0.0、2.4.5 和 7.7.0 搭配 2.4.5 各通过 8 项终端回归。Windows 的原生进程中断、选中菜单后缩放与断开、空行历史、工具卡住时搜索和退出各通过 60 轮。直接与父 Shell 两类会话共 360 次原生进程中断。7.6.11 的其他构建记录见[中断复查](p7-windows.md)。
- 在相同三种组合上分别复测中文和英文。每种语言使用 6 条公开输入和四种触发方式。Blueberry 的自动菜单与 F6、配置命令包的 PSCompletions 8.0.6 的 Tab 与 F6 各自 36/36 命中前三并正确回填，双方各 72/72。这组回归未交换先后顺序，不比较速度。
- WSL Ubuntu 22.04.5 的 Zsh 干净配置 30 项、日常配置 18 项及各自的 Conda 切换和恢复均通过。Bash、Zsh、Fish 4.9.3 各完成 60 轮 PTY 和 60 轮 tmux。tmux 每轮包含手动和自动两种入口。Fish 3.3.1 和 4.9.3 各通过 30 项菜单检查。Linux PowerShell 7.6.6 的自动和手动模式在中英文环境合计正确回填 36 次。
- 同包还完成了安装、升级中断恢复、回退、卸载重装、[ROS 2 图测试](p7-ros.md)和[隔离图形终端](p7-desktop.md)检查。独立题集与人工桌面检查另行验收。

## Windows 的公开回填复测

用 `26d239d1` 的 Windows 核心包在独立的 ConPTY 会话里重复[六个公开输入](holdout-v1.md)。包含光标后文、命令别名的参数和中文空格路径。核对原版编辑器、Blueberry、PSCompletions 8.0.6 和已配置命令包的摘要。每格含中文、英文各 6 次，数字分别为前三命中与正确回填次数。每次都读取真实编辑行。

| PowerShell | PSReadLine | Blueberry 自动 | Blueberry F6 | PSCompletions Tab | PSCompletions F6 |
| --- | --- | ---: | ---: | ---: | ---: |
| 5.1.26100.10248 | 2.0.0 | 12 / 12 | 12 / 12 | 12 / 12 | 12 / 12 |
| 5.1.26100.10248 | 2.4.5 | 12 / 12 | 12 / 12 | 12 / 12 | 12 / 12 |
| 7.7.0 | 2.4.5 | 12 / 12 | 12 / 12 | 12 / 12 | 12 / 12 |

双方各 72 次全中，已知任务的回填打平。这一轮没有交换顺序，只用于回归，不对比速度。初装、独立题和其他宿主单独判断。Windows 包 SHA-256 为 `57F7CDC5968A90130E2EA981A611022C5AA65953747DAE8D39477C725E0E6D11`。

## Bash、Fish 和 Zsh 的公开演练

[七条公开输入](../../scripts/test-collector-sessions.py)覆盖 Git 命令与后文、GNU grep、Python、Conda、ROS 2 和中文空格路径。使用新 GNU 包 `a3b5e5a1`，每个 Shell 都测试中文、英文和自动、手动两种入口。WSL Ubuntu 22.04（Fish 4.9.3）以及 Ubuntu 24.04 容器（Fish 3.7.0）分别完成 84 次，均命中前三并读回正确的完整编辑行。

另在断网的 Ubuntu 22.04.5 容器中加载 Conda 23.11.0 和 ROS 2 Humble 的 274 个包。七条输入外增加 Conda 环境名、ROS 2 包名、启动文件名和英文目录。中文版在三个 Shell 上用自动与手动两种入口，共 66 次均命中前三并正确回填。此前一次环境自检中，`ros2 --help` 返回成功但有插件因缺少 BLAS 依赖未加载。补齐依赖后重跑，采集器也要求初始化时的错误输出为空。

- 最初 Bash 回显最后一个字符后，采集器把短暂保留的旧选项当作新菜单，过早发送了 Tab。Fish 原生预测文字也曾被读作实际输入。已改为核对完整的新选中行和 Fish 光标列，并用[合成片段](../../scripts/test-zsh-collector.py)重放这两类情况。
- 在另一组无 Conda 与 ROS 2 环境的断网容器中，用 Bash 和 Fish 4 核对 PSCompletions 8.0.6 的 Tab 和临时 F6 调用，区分初次使用与已配置包。早期试跑漏掉对照工具目录标签的末尾斜杠，Fish 预测也曾误触读行按键。修订后重跑。这里只检查采集器行为，不以缺少依赖的题目比较胜负。这些输入均已知，不能替代封存题。

在 [Ubuntu 24.04 作业](https://github.com/Drtxdt/Blueberry/actions/runs/50640853049/job/156260916634)中，Zsh 对部分补全目录发起了权限确认，未到达第一个编辑提示符。两边的隔离测试环境现使用相同的 [`compinit -i -D`](https://zsh.sourceforge.io/Doc/Release/Completion-System.html)，让 Zsh 排除权限不安全的目录，保留安全检查。测试在私有父目录内放置模拟的可写目录，核对该目录的命令没有注册，同时系统 Git 补全仍可用。此改动只用于测试会话。 复测在两个发行版各通过 15 个采集器测试，Ubuntu 24.04 的 Zsh 另完成了 28 次公开输入。

[下一轮同一个作业](https://github.com/Drtxdt/Blueberry/actions/runs/50650733644/job/156291713412)再次出现权限确认。上次用 `zsh -dfc` 验证，未覆盖 Ubuntu 系统配置先于用户脚本调用 `compinit` 的路径。Ubuntu 24.04 容器中在私有父目录内准备可写的测试补全目录，用 PTY 启动交互式 Zsh，复现了 `Ignore insecure directories` 提示。即使回答 n，后面的用户脚本仍能运行，退出码为零，因此不能只检查退出码。

现在仅在对照用的隔离会话进入 Zsh 前设置 [`skip_global_compinit=1`](https://bugs.debian.org/cgi-bin/bugreport.cgi?bug=622933)，由测试配置统一执行安全检查。相同 PTY 输入没有提示，模拟的不安全函数没有注册，系统 Git 补全仍可用。回归同时跑加载系统配置的交互模式和跳过配置的手动初始化模式，核对诊断输出、退出码与无缓存写入。普通用户的登录配置没有改变。

[Fish 的第 52 轮](https://github.com/Drtxdt/Blueberry/actions/runs/50640853049/job/156260916764)在手动模式漏掉测试函数。日志中的原生 Tab 回填和后续函数定义连在了一起。仅凭屏幕上出现文件名后缀无法确认编辑器已经处理完上一键。[测试会话](../../scripts/test-unix-sessions.py)现临时绑定 F10，先读取完整编辑行，确认原生 Tab 已经回填目标文件、Ctrl+C 已经清空输入，再逐一确认两个函数已经定义。保留原来的屏幕回显和补全检查。WSL Ubuntu 22.04 的 Fish 4.9.3 与 Ubuntu 24.04 容器的 Fish 3.7.0 各复测两轮，均通过。单次复测不能替代 60 轮回归。

## Linux PowerShell 的公开演练

`a3b5e5a1` 在 WSL、PowerShell 7.6.6 和私有 PSReadLine 2.4.5 上运行[公开输入](../../scripts/test-collector-sessions.py)，另含英文命令名、管道和中文路径的 PowerShell 引号。中英文各用自动、F6 跑九次，36 次均命中前三且回填整行。18 个采集器测试也通过。

禁网 Ubuntu 22.04 容器加载真实的 Conda 23.11.0 和 Humble 后，另加环境名、包名、启动文件名，中文自动与 F6 各十二次均正确。对照工具核实 PowerShell Gallery 8.0.6 的根模块和两个二进制，在离线初次使用和有补全包的环境分别检查 Tab 与 F6。已看到两种工具都能回填 `git sw` 并保留光标后的 ` --`（对照侧已装 Git 包）。也有未命中，包含对照工具没有安装相应包的 ROS 2。此处只验证如何取数，没有冻结共同题或比较优劣。

两次环境检查中断已保留。第一次把同名脚本和根模块的版本一同转换为字符串，第二次用默认方式查询隐藏的 ROS 错误文件。修正后分别核对根模块路径和脚本报告版本，并显式检查隐藏文件。未读取封存任务。

## 新采集器的公开演练

2026-12-20 核对了 [PowerShell Gallery 当前包](https://www.powershellgallery.com/packages/PSCompletions)和 [rfig 最新发布页](https://github.com/tamia6/rfig/releases/latest)，分别指向 8.0.6、0.3.1。正式发布时再核对。[Zsh 采集器](holdout-v1.md#linux-交互式采集)另用临时公开样例验证最后一个字符、光标后文、中文目录名、两种语言和两种工具顺序。没有打开登记的题集。

- 断网的 Ubuntu 22.04.5、Zsh 5.8.1 使用 71 个已核验的离线包另建 Conda 23.11.0 环境，Python 3.8.18 和 pip 23.3.1。系统 Python 3.10.12 加载 ROS 2 Humble，检查帮助无插件报错，列出 274 个本地包。
- 公开样例包含 Git 切换、GNU grep、在已有 ` --` 前补全 Git、导出与激活 Conda、pip 安装、ROS 2 子命令、包和启动文件、`./Orchid/` 与 `./项目 文件/`。路径按菜单目录名查找，回填需保留路径分隔符。单引号和反斜杠转义在演练前明确为可接受形式。
- 当时的 Next 分别与两种安装的 PSCompletions 走手动路径，与 rfig 走自动路径。三组各 11 个输入 × 两种语言 × 两个顺序。Blueberry 132 次均命中前三且回填整行。对照中也观测到有候选却未改写输入的情况。演练含超出共同支持范围的输入，不据此排名或比较速度。
- 早期演练把菜单上的 `Orchid` 与要插入的 `./Orchid/` 混为同一字段，还会截断空格后的文字。另一次只接受每行都重画的界面，误判了 rfig 的局部刷新。修订识别规则后从头重跑。完整路径、局部更新和未改变的单选项已纳入 [CI 测试](../../scripts/test-zsh-collector.py)。

## `e6c0d89f` 的两轮复测

`e6c0d89f` 使用[当时的试用包](p7-next.md)。[空目录安装](p7-e6c0d89f-fresh.json)和[已配置包](p7-e6c0d89f-configured.json)采用同样的公开任务、原生补全和触发规则。每个安装方式每个入口 80 次操作，前三命中与正确回填均为 80/80。两种语言各两轮，每组 19 个计时输入。下表给出四组 P95 的范围，单位为毫秒，完整时钟和回填行在链接中。

| 安装 | 入口 | 输入到可见 | 触发到可见 | 触发到正确回填 |
| --- | --- | ---: | ---: | ---: |
| 空目录 | Blueberry 自动 | 1.957–4.303 | 1.957–4.303 | 5.052–9.694 |
| 空目录 | rfig 自动 | 85.568–116.576 | 85.568–116.576 | 146.007–189.925 |
| 空目录 | Blueberry F6 | 4.877–6.314 | 4.185–5.923 | 8.229–12.665 |
| 空目录 | PSCompletions Tab | 40.733–54.679 | 40.499–54.297 | 64.808–79.101 |
| 空目录 | PSCompletions F6 | 41.721–61.714 | 41.471–60.957 | 62.200–81.165 |
| 已配置 | Blueberry 自动 | 1.280–3.141 | 1.280–3.141 | 4.644–10.976 |
| 已配置 | rfig 自动 | 83.734–92.897 | 83.734–92.897 | 144.320–153.372 |
| 已配置 | Blueberry F6 | 4.062–8.995 | 3.797–8.448 | 7.066–15.077 |
| 已配置 | PSCompletions Tab | 67.375–78.632 | 67.174–78.350 | 94.913–109.748 |
| 已配置 | PSCompletions F6 | 69.300–74.768 | 69.063–74.498 | 91.576–100.313 |

12 组对照两轮的触发到可见、触发到回填 P95 均为 Blueberry 较低。各组按题计时包含导航和读回，详见下文。手动入口有一组触发至可见 8.448 ms。主机同时运行其他验证。这些结果仅支持本次公开任务的比较。[硬门槛](p7-performance.md)和独立题另行验证。

```bash
python3 -B docs/validation/score-typing.py \
  docs/validation/p7-e6c0d89f-fresh.json docs/validation/p7-e6c0d89f-configured.json \
  --sha256 54eb39aaa283faa242198c9c362b38a8f8b8d53572a75d533e979545cb0a6fc8
```

## 上一轮 Next `c446bc64`

上一轮 [Next 包](p7-next.md) `c446bc64` 在全部工具启用 Zsh 原生补全的条件下重复下文的[补充对照](#补充对照启用-zsh-原生补全)。[空目录安装](p7-c446bc64-fresh.json)与[已配置包](p7-c446bc64-configured.json)各测 400 次。每行对应两种语言、两轮顺序相反的操作，前三命中与正确回填均为 80/80，准确性持平。每组 20 条中的 19 条计时，各列给出四组 P95 的最小值和最大值，单位为毫秒。主机同时进行其他测试。

| 安装 | 入口 | 输入到可见 | 触发到可见 | 触发到正确回填 |
| --- | --- | ---: | ---: | ---: |
| 空目录 | Blueberry 自动 | 2.204–5.839 | 2.204–5.839 | 11.157–17.222 |
| 空目录 | rfig 自动 | 86.408–97.084 | 86.408–97.084 | 144.415–161.949 |
| 空目录 | Blueberry F6 | 4.142–6.588 | 3.786–6.012 | 6.867–14.440 |
| 空目录 | PSCompletions Tab | 37.783–50.967 | 37.361–50.566 | 57.876–70.997 |
| 空目录 | PSCompletions F6 | 39.068–45.121 | 38.878–44.885 | 56.621–63.865 |
| 已配置 | Blueberry 自动 | 1.368–4.627 | 1.368–4.627 | 9.344–14.101 |
| 已配置 | rfig 自动 | 87.131–104.490 | 87.131–104.490 | 151.221–164.492 |
| 已配置 | Blueberry F6 | 3.777–9.249 | 3.539–8.512 | 6.899–18.350 |
| 已配置 | PSCompletions Tab | 78.680–85.072 | 77.647–84.227 | 101.993–107.504 |
| 已配置 | PSCompletions F6 | 71.491–92.226 | 71.134–91.688 | 97.329–119.717 |

按安装方式、语言和触发方式配对，自动菜单对比 rfig，手动菜单分别对比 PSCompletions 的 Tab 和 F6。12 组在两轮中的触发至可见、触发至正确回填 P95 均为 Blueberry 较低。公开任务首轮就参与过调优，不能用作盲测。手动模式有一组触发至可见 P95 为 8.512 ms，这里的可见目标可能需要翻看列表。单独的[绝对性能门槛](p7-performance.md)仍以规定场景逐组判断。

从两份原始行复算每轮分布、命中、回填与纳秒差值可运行

```bash
python3 -B docs/validation/score-typing.py \
  docs/validation/p7-c446bc64-fresh.json docs/validation/p7-c446bc64-configured.json \
  --sha256 350b0db29866d2511103df6dd727e42f043f2166c59dbbe89d480cda5a0120e3
```

## 同机对照

- WSL 中的 Ubuntu 24.04 断网容器，Zsh 5.9、Git 2.43、GNU grep 3.11。每组有单独的临时 HOME。首次初始化发生在计时前。
- [PSCompletions 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6) 使用发布包的 Linux x64 程序和 Zsh 适配器。按[第五阶段](p5-ecosystem.md)准备 Git 和 GNU grep 包及命令映射。分别用 Tab 和 F6 触发，选中目标并确认在备用屏幕后用 Enter 接受。
- [rfig 0.3.1](https://github.com/tamia6/rfig/releases/tag/v0.3.1) 使用发布包及其 Zsh 集成，完成初始化并启用原生补全。自动显示后用右箭头接受。所用压缩包 SHA-256 为 `4ad70be557f530cd140a897d3aaf6093fa3424459ae30651feeeeef3c2781838`。
- Blueberry 自动菜单和 F6 菜单均用 Tab 接受。全部工具以同一段输入开始。解析 PTY 可见区域，按需向下导航，只在确认目标选中后接受。用 F10 只读探针检查真实 ZLE 缓冲区。没有执行被测命令。
- [公开任务](../../tests/fixtures/zsh-shared-timing.json)每组 20 条，每种界面语言两轮，第二轮反转工具顺序。语言设置不保证每款工具均有翻译。定时脚本核验题集、可执行文件、适配器和包映射。每个工具的每种模式共 80 次，计时 76 次。
- `git diff-` 在预检时已知 Blueberry 缺少子命令，两次报告都计入准确率，均不计时。计时的 19 条出现失败时保留缺失项，复算时按无穷大排序。每组只有 19 个计时输入，最近秩 P95 即该组最大值，不能外推到真实用户分布。

## 两次结果

[首测原始行](p7-known-zsh.json)来自 `058d1b38`。两种 Blueberry 入口的前三命中和正确回填均为每组 19/20，缺失的是 `git diff-`。三组对照均为 20/20。加入 Git 的 diff-files、diff-index 和 diff-tree 后，[复测原始行](p7-known-zsh-followup.json)来自 `4a9ad56f`。全部五种模式每组两个指标均为 20/20，准确率持平。修复直接使用过本题。

复测每列为毫秒。手动的输入到可见包括等到输入回显再发唤起键的时间。自动菜单从写入末次输入计时。回填时间包含导航、测试程序判断和读取实际缓冲区，不能当作程序内部处理耗时。差值为 Blueberry 减去对应模式的对照值，自动对照 rfig，F6 对照同键的 PSCompletions。

| 语言 | 轮 | 入口 | 输入到可见 P95 | 触发到可见 P95 | 触发到回填 P95 | 可见差值 | 回填差值 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| zh-CN | 1 | auto | 3.522 | 3.522 | 8.795 | -80.709 | -140.421 |
| zh-CN | 1 | rfig | 84.231 | 84.231 | 149.216 | — | — |
| zh-CN | 1 | manual | 6.355 | 5.861 | 11.917 | -58.376 | -74.997 |
| zh-CN | 1 | psc-tab | 66.520 | 66.107 | 88.968 | — | — |
| zh-CN | 1 | psc-f6 | 64.530 | 64.236 | 86.913 | — | — |
| zh-CN | 2 | psc-f6 | 79.059 | 78.538 | 98.447 | — | — |
| zh-CN | 2 | psc-tab | 69.343 | 69.178 | 93.417 | — | — |
| zh-CN | 2 | manual | 3.919 | 3.380 | 5.934 | -75.158 | -92.512 |
| zh-CN | 2 | rfig | 84.581 | 84.581 | 152.575 | — | — |
| zh-CN | 2 | auto | 3.601 | 3.601 | 13.003 | -80.980 | -139.572 |
| en-US | 1 | auto | 4.260 | 4.260 | 9.609 | -82.629 | -149.896 |
| en-US | 1 | rfig | 86.889 | 86.889 | 159.505 | — | — |
| en-US | 1 | manual | 5.299 | 5.135 | 7.358 | -72.064 | -92.020 |
| en-US | 1 | psc-tab | 70.356 | 69.992 | 95.385 | — | — |
| en-US | 1 | psc-f6 | 77.786 | 77.199 | 99.378 | — | — |
| en-US | 2 | psc-f6 | 70.217 | 70.010 | 93.662 | — | — |
| en-US | 2 | psc-tab | 70.597 | 70.366 | 96.593 | — | — |
| en-US | 2 | manual | 6.658 | 5.984 | 13.120 | -64.026 | -80.542 |
| en-US | 2 | rfig | 93.166 | 93.166 | 162.929 | — | — |
| en-US | 2 | auto | 5.637 | 5.637 | 24.138 | -87.529 | -138.791 |

## 如何复算

在仓库根目录运行。两份 JSON 保存纳秒级观测值、候选排名、编辑行和标识。审计程序在每组同时计算 P50、P95 和缺失数。

```bash
python3 -B docs/validation/audit-typing.py
python3 -B docs/validation/audit-typing.py docs/validation/p7-known-zsh-followup.json
```

重新采集需要在隔离环境里将 rfig 所在目录放在 PATH 首位，提供 pyte 和上述已核对的三个程序。使用新的结果文件。

```bash
python3 -B scripts/compare-typing.py "$exe" "$psc_dir" "$rfig_dir" \
  tests/fixtures/zsh-shared-timing.json "$new_report" --setup legacy
python3 -B docs/validation/audit-typing.py "$new_report"
```

## 补充对照，启用 Zsh 原生补全

用相同的 `4a9ad56f` 程序和公开任务，在所有入口启用 `compinit -D`，Blueberry 在临时 `.zshrc` 中先完成初始化。空目录安装组 [fresh](p7-native-fresh.json) 让原版适配器在断网条件下自行生成默认数据，核查前后仅有内置 psc 包，Git 和 grep 可用 Zsh 的原生补全。另一组 [configured](p7-native-configured.json) 已安装 Git 和 GNU grep 包并配置正确的命令映射。两组均在计时前完成工具初始化，设置本轮语言。PSCompletions 的 Tab 为默认键，F6 为同键比较临时增加的绑定。每次试验用只读探针回查。若有不显示菜单就完成的正确插入，计入回填，不计排名，也不推定可见时间。

每行有中英文各两轮，前三命中和正确回填分别以 80 次为分母。表内时间列给出四个 19 题组的 P95 最小值至最大值，单位为毫秒。每种语言在各自的两轮中交换工具顺序。各组的分位数可以从原始行复算。两组的前三和回填均持平。两轮中 Blueberry 的自动和 F6 入口在相应可见及回填计时上均较短。F6 入口有超过 8 ms 的记录。这里的同题计时与[完整的性能门槛](p7-performance.md)使用不同的场景和统计单位。

| 安装 | 入口 | 前三 | 回填 | 输入到可见 | 触发到可见 | 触发到回填 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| fresh | auto | 80 | 80 | 3.626–6.076 | 3.626–6.076 | 11.087–20.164 |
| fresh | rfig | 80 | 80 | 85.751–98.374 | 85.751–98.374 | 153.254–168.861 |
| fresh | manual | 80 | 80 | 8.878–11.069 | 8.120–8.704 | 15.524–19.053 |
| fresh | psc-tab | 80 | 80 | 51.836–61.153 | 51.588–60.444 | 72.202–86.470 |
| fresh | psc-f6 | 80 | 80 | 46.992–64.644 | 46.268–63.974 | 64.321–85.315 |
| configured | auto | 80 | 80 | 3.967–4.123 | 3.967–4.123 | 9.930–16.620 |
| configured | rfig | 80 | 80 | 82.047–98.629 | 82.047–98.629 | 157.485–179.971 |
| configured | manual | 80 | 80 | 8.735–9.249 | 8.004–8.523 | 14.484–17.973 |
| configured | psc-tab | 80 | 80 | 82.052–87.544 | 81.366–87.185 | 101.774–108.422 |
| configured | psc-f6 | 80 | 80 | 82.145–87.771 | 81.540–87.163 | 102.194–106.708 |

```bash
for profile in fresh configured; do
  python3 -B docs/validation/audit-typing.py "docs/validation/p7-native-$profile.json"
  python3 -B scripts/compare-typing.py "$exe" "$psc_dir" "$rfig_dir" \
    tests/fixtures/zsh-shared-timing.json "$out/$profile.json" --setup "$profile"
done
```

## 方法修订

一次早期试验因 pyte 0.8 读取宽字符的空续格中断，未形成完整报告。另一次只接受空格形式的 GNU grep 选项，把 rfig 的等号形式算成错误。GNU grep 3.11 接受 `--after-context=1` 和 `--after-context 1`。修订后重新固定题目和允许的词形并重跑所有组。只对照选项词形，忽略末尾空格。即使选项名正确，等号后有空格时仍可能需要编辑才能续填数值，本组不证明参数值可直接接续。原试跑日志仅留本机。
