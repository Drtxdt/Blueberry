# 1.0 未见任务登记

在 `ac4a259` 之后的第一处产品改动前，已从本机工具帮助、元数据、ament 索引和随机路径抽取两套各 100 项任务。按工具轮转，在可唯一识别的前缀中随机抽样，并过滤已知测试样例。两套输入互不重复，可能覆盖相同工具或目标。未调用任何补全引擎筛题。[摘要和分层配额](holdout-v1.json)按原始字节计算 SHA-256。两套题与生成程序留在本地。

| 每套类别 | 数量 | 适用范围 |
| --- | ---: | --- |
| 通用开发 | 20 | 已安装对应工具的各 Shell |
| Unix 14、目录 6 | 20 | Unix Shell，目录按题目创建 |
| Python 12、Conda 8 | 20 | 已加载对应环境的各 Shell |
| ROS 2 12、工作区 8 | 20 | Unix Shell，已加载相同的 Humble 索引 |
| PowerShell | 20 | 有相应命令及参数的 PowerShell |

冻结候选包后先核验第一套摘要，逐题核对依赖、输入是否有效和期望回填，再运行引擎。保留无效题和理由，出现样本不足须补充独立样本。第二套保留给揭题后的独立复验。日常五组已知故障只作公开回归。

按真实编辑行判断，允许 Shell 等价引用和词尾的一个分隔空格，目录须保留分隔符。前三命中看前三个可选项，回填须能在不执行命令的情况下写入预定目标并保留后文。记录无结果、超时、错误写入和未支持场景。按 Shell、语言、默认或充分配置分别统计，两轮交换先后顺序。计时前锁定共同支持且需要改写输入的任务，逐键起点和手动唤起键起点分报。

## 冻结后如何复算

[audit-holdout.py](audit-holdout.py) 只做离线复算。用[公开例子](../../tests/test_holdout_audit.py)检查规则，无需接触未见题。两个安装方式、不同 Shell、自动与手动触发分开建立对照。每个对照按以下步骤进行。

1. 先验证已揭晓题集的原始摘要。人工对照原题、工具版本和依赖顺序审核每一题。按原顺序赋予 `id`，保留来源组 `group`。区分共同支持、额外覆盖、环境不适用或原题无效。保留所有排除理由。复算工具能核对摘要、次序和配额，原题语义和适用性仍须逐项审核。
2. 为每题预先写明光标前的文字、后文、可选项标签和允许的完整编辑行。等价引号需提前声明。事先指定共同且确需改写的计时题，登记 Shell、终端、机器代号、缓存、对照版本、包及程序摘要。保存审定文件的原始 SHA-256，之后才开始计时。
3. 每种语言按相反的工具顺序各跑两轮。采集可选行标签、实际编辑行和整数纳秒时钟。自动以最后输入为起点。手动另记最后输入至按键的间隔。直接回填可以得到正确回填分，不能据此虚构前三名或菜单时间。漏弹、错误回填和超时留在对应分母内，缺失的时钟按无穷大排位，分位落在缺失项上输出 `null`。
4. 在本机用 `python -B docs/validation/audit-holdout.py review.json observations.json --plan-sha256 "$review_sha" --deck "$opened_deck"` 复算。每个对照按语言、轮次输出覆盖、共同任务、缺失数、P50、P95 和差值。复算完成本身不代表已通过。缺题、原题无效、依赖不足或未覆盖的 Shell 仍需单独交代。

### 如何读两轮对照

`context` 标明此份审定文件绑定的 Shell、终端、安装方式、缓存、对照版本、触发键和程序摘要。`scopes` 列出各类任务数。先核对缺失依赖、不可用题、无效题与共同题，再看 `results` 的逐轮样本数、分组命中、正确回填和各段时钟。

`repeatability` 对每种语言单独检查先后交换的两轮，保留原始纳秒精度。只有两轮都满足下列条件，该组共同任务才标为 `supported`。

- 正确回填和前三命中均不低于对照，且至少一项领先。双方两项全满按 `perfect_tie` 计平。只有两轮都领先才会得到 `accuracy_lead_repeated=true`。
- 触发至正确候选可见、触发至正确回填两项 P95 都严格低于对照。末次输入至可见的时钟另列。没有共同计时题、某项 P95 缺失、任一轮有速度指标打平或落后都标为 `unproven`。直接插入没有菜单时保留其正确回填和缺失的可见时钟。

该判定只描述本次题集、配置、语言和触发方式。它不能证明所有环境均领先，也不能替代独立复验、硬门槛和发布确认。公开小样例的判定测试可用 `python -B tests/test_holdout_audit.py` 复现。

### 选中行与超时

两端均保留目标第一次可见时的标签次序和时钟。只有一行高亮时，才从该行向上或向下移动所需的行数。移动后再次确认目标高亮，出现多处高亮或始终没有高亮时不接受。Unix 编辑行末的空格另查光标，避免把仅有控制指令的响应认成最后一次输入。

菜单等待仍为 1.5 秒，移动后确认仍为 0.5 秒。等待期满时记录 `timed_out`，每轮分别统计两方的 `timeouts`。已经按时可见的目标仍保留排名，迟到的菜单和直接回填均不能补分。清场时额外等待仅用于识别迟到的菜单并取消。Linux 上限为 2 秒，Windows 上限为 12 秒。随后读取实际编辑行。没有读回证据时整次采集仍报中断。

在 [`57070c66` 两个原包](p7-next.md)的公开演练中，Windows 5.1 配 2.0.0 的一次对照未读到首题编辑行。复测 `Get-Ch` 时，1.5 秒内未看到菜单，发送 F10 后才出现 `Get-ChildItem`，没有拿到编辑行。改为清场后再读取，三个组合按下文六题、四种触发方式、两种语言完成 144 次。两种 5.1 的对照在 `Get-Ch` 上共超时 8 次，每次仍能继续下一条路径题。这些已知输入用于验证采集器，未参与独立计分。

### 第一套正式对照的配置

[第一组实测与中断记录](p7-holdout-57070c66.md)使用冻结的 `57070c66` 原包。充分配置组在两端使用同一份 [PSCompletions 8.0.6 命令清单](holdout-packages.json)。用原版程序从项目的 Gitee 源安装清单列出的 20 个包，设置 `alias add pip pip3`，保留原生补全与默认 Tab。F6 组只在临时副本里改键。采集前核对 `package_manifest`（清单按 LF 计算的 SHA-256）、设置、所有 89 个文件及实际命令映射。之前 13 个包的公开演练仍用[原清单](powershell/packages.json)。初装组只保留原装环境。

Linux 的 `jammy-humble-py310` 场景启用相同的 ROS 2 Humble 与 Conda 基础环境，再把系统 Python 3.10 创建的虚拟环境 `/candidate/venv/bin` 置顶。逐个会话验证 python3、pip3 的解析结果。Bash 预先加载发行版自带的按需补全函数，避免只读取已注册函数的入口漏掉原生支持。前缀发送后等 180 ms，若还没回显完整，先核对前缀并重新留出 180 ms，确认这一行仍正确后才发送最后一键。无法确认时保留中断。

第一套的第二次采集为前缀核对另留 2 秒。Zsh 对 rfig 再次中断后，新采集器将这个准备上限改为 20 秒，对两方一致。Windows 的新采集器在进入测试前先确认初始化命令已完整回显，再发送一次 Enter。使用新采集器的组另行登记。两端都保持最终按键的 1.5 秒菜单等待、0.5 秒导航确认和各自的超时清场限制。

## Linux 交互式采集

[采集器](../../scripts/collect-zsh-holdout.py)在独立的 Linux x86_64 环境运行。使用禁网容器、只读工具目录、无个人配置的临时 HOME。按 `shell` 选择 `zsh`、`bash`、`fish` 或 `pwsh`，需要原生补全和 pyte。测试 PSCompletions 时要求 Fish 4 或以上。rfig 这组使用固定的 Zsh 适配器。对照程序和本地补全包只来自已经核验的独立安装。仅在批准的原包和审定文件冻结后使用原题。脚本固定两种语言和前后两种工具顺序，报告路径必须不存在。

```bash
python3 -B scripts/collect-zsh-holdout.py review.json "$opened_deck" "$bundle" \
  "$peer_root" observations.json --plan-sha256 "$review_sha"
python3 -B docs/validation/audit-holdout.py review.json observations.json \
  --plan-sha256 "$review_sha" --deck "$opened_deck"
```

- 在审定文件中写入完整的 `commit`、GNU 归档的 `package` 和 `blueberry`、`editor`、`peer` 三个程序的 SHA-256。为 PSCompletions 固定命令到包的 `mappings` 和包到更新摘要的 `packages`。离线首次使用、已装包和 rfig 分开登记。rfig 和空目录的 `packages` 为空对象。其他组必须核实每个适用程序实际可用、版本一致。
- `fixture` 选 `plain` 或 `jammy-humble`。后者需要容器中经核验的 `/opt/ros/humble` 和 `/candidate/miniconda3`，同一会话加载两者。提前检查 `ros2 --help` 无插件错误、可用包及依赖、Python 和 Conda 版本。记录容器、挂载内容和工作区摘要。只能传固定环境名和测试用相对目录列表 `directories`，不接受自定义初始化命令。
- 目录题设置 `path` 为 `true`。在 `labels` 登记真实可选列的目录名，保留内部空格。同一目录在不同工具中可能显示为 `Orchid` 或 `Orchid/`，须在计时前登记允许的词形。在 `buffers` 写出完整路径、允许的转义或引号、末尾斜杠及后文。用 Ctrl+B 把光标放在后文前，再发送最后一个字符。只在已确认选中的备用屏幕菜单里给 PSCompletions 发送回车。最后用各自的原生接口读取并清空编辑行。Zsh 读取 `BUFFER`，Bash 读取 `READLINE_LINE`，Fish 读取 `commandline -b`。
- 自动菜单须出现最终输入，刷新菜单时允许局部重绘。旧列表加一次普通回显不计。Zsh 若之前就只有一项、已选中且输入后仍匹配，记录为 `retained`，以最后输入后的回显为可见时间。此项仍须核对真实回填。Bash 和 Fish 每次重画列表，须等新一帧中出现实际选中行和绘制结束标记。Fish 的灰色预测可能与目标文本相同，判断已输入字符时另查光标列。中断时留下已采集的行，带 `failed` 的报告不能通过复算。
- `python3 -B scripts/test-zsh-collector.py` 使用公开的终端片段，覆盖局部重绘、保留候选、空格路径、后文、直接回填、控制字符和主屏幕的回车保护。`python3 -B scripts/test-collector-sessions.py /path/to/blueberry` 只用公开例子验证三个真实 Shell 的中英文、自动和手动路径。Linux PowerShell 使用 `--shell pwsh` 单独执行。Windows、真实桌面和原题适用性仍须另外验收。

### Linux PowerShell 7.6

[会话脚本](../../scripts/pwsh_observer.py)复用相同的计时、顺序和复算。除两个 Linux x64 二进制外，PSCompletions 根目录还须有 [PowerShell Gallery 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6) 的原始 `.psd1`、`.psm1`、`.ps1` 和自带的 `completions/psc`。采集前校验三份入口文件。模块清单还注册一个同名脚本，核对版本时要求恰好有一个来自指定路径的根模块。离线首次安装只由原模块初始化，验证已装包恰为 `psc`。充分配置时单独核实映射和更新摘要。用副本切换语言和 F6，另一组保留 Tab，启动后验证对应按键确实绑定了对照菜单。

两个工具都关闭预测文字和历史保存，用 PSReadLine 的 `GetBufferState` 读取整行后撤销。只在备用屏幕中确认已选中的对照项，主屏幕另有 Enter 保护。手动与自动时钟和另三个 Shell 一致。仅支持单行输入，后文如含 UTF-16 代理对，采集前须单列为采集限制，不能按错位光标计时。`jammy-humble` 只从固定路径导入约定的工具环境变量并检查 ROS 插件。

## Windows 交互式采集

[Windows 采集器](powershell/holdout_windows.py)使用和[历史对照](powershell/README.md)相同的 120 × 30 ConPTY 中转程序和 UTF-8 解码器。需要隔离的 Windows x64 测试账户、CPython 3.13、pyte、wcwidth、已核验的 Windows 核心包、独立的 Gallery 8.0.6 原模块、指定版本的原版 PSReadLine 与按上述说明构建的 `paired_conpty.exe`。使用离线环境和专用合成工作目录，不传入个人配置。启动脚本无任务文本，禁用历史保存和预测。目录用 `directories` 登记相对路径。只收录能够在 120 列显示的单行编辑，后文不含 UTF-16 代理对。

除通用审定字段外，提前记录以下信息。文件摘要均使用 SHA-256 小写十六进制。

- `fixture` 为 `win-clean`。登记 `shell` 为 `powershell` 或 `pwsh`、`editor` 为对应 Shell 的文件摘要，`psreadline` 为 `2.0.0` 或 `2.4.5`。PowerShell 7 只测 2.4.5。`stock` 登记独立原版 PSReadLine 清单同目录的 psd1、psm1、ps1、dll 文件名和摘要。`relay` 记录中转程序摘要。另核对实际载入的编辑器 DLL。
- `package`、`commit` 和 `blueberry` 对应原始 ZIP、提交和其中的 EXE。`peer` 为 Windows x64 版 psc.exe 的摘要。入口脚本和菜单程序同时核对[既有登记](powershell/study_builds.py)。初装组只保留自带的 psc，`packages` 和 `mappings` 为空对象。充分配置组须核对[全部命令包文件](powershell/packages.json)、`settings` 的 settings.json 摘要、`mappings` 的命令到包映射与 `packages` 的 .update 值。附加工具按 `--tool` 顺序在 `tools` 登记文件名、摘要二元组，逐项核对 Shell 实际解析的工具。
- 每个会话重新建立空白目录。逐键从最后一键开始，手动等待回显后再发送 Tab 或 F6。读屏排除右栏、页脚和旧帧。只有在选中目标行后才确认，编辑器级回车保护拒绝执行意外输入。用 F10 通过 PSReadLine 的 `GetBufferState` 获取整行，读取后先记 Windows 性能计数器，再执行撤销和写盘。测试脚本校验父子时钟处于同一范围。菜单时间、实际编辑行时间和直接插入按统一规则复算。

```powershell
python -B docs/validation/powershell/holdout_windows.py $review $deck $zip $module $shell $stockManifest $relay $report --plan-sha256 $reviewSha --data $fixture --tool $gitExe
```

`--data` 指向已核验的测试配置目录，初装组省略。额外工具按审定顺序重复指定。缺失的依赖或共同任务单独披露。先用 `python -B tests/test_windows_holdout.py` 验证公开屏幕片段，真实对照须另行采集、留存并复算。

### Windows 公开输入检查

要单独验证 Blueberry，可以使用[公开用例](../../scripts/test-collector-sessions.py)。只需要本地构建的程序、上述 Python 依赖和中转程序，无需对照包或题集。默认检查两种 Windows PowerShell 5.1 编辑器和 PowerShell 7 的中英文自动及 F6 菜单。可通过 `--shell powershell` 或 `--shell pwsh` 单独选择。程序从编辑器读回整行，检查目标在前三、成功回填、后文完整。

```powershell
cargo build --locked --example paired_conpty
$venv = Join-Path ([IO.Path]::GetTempPath()) ("blueberry-pty-" + [Guid]::NewGuid().ToString('N'))
python -m venv $venv
$reader = Join-Path $venv 'Scripts/python.exe'
& $reader -I -m pip install --only-binary=:all: --require-hashes -r scripts/requirements-conpty.txt
& $reader -I -B scripts/test-collector-sessions.py $exe --relay target/debug/examples/paired_conpty.exe
```

用 `83bbaa47` 的 Windows 核心包（ZIP SHA-256 为 `F1EEC83477AC4F7C34D8A7BDFA70AB4643B7DBD32E2928998CE0348810EB01DF`）和 PSCompletions 8.0.6 的 13 份固定命令包检查读屏、触发和撤销。编辑器组合为 5.1.26100.10248 配 PSReadLine 2.0.0 或 2.4.5、7.7.0 配 2.4.5。每种组合依次检查中文和英文，使用 Blueberry 自动、Blueberry F6、PSCompletions Tab、PSCompletions F6 四种触发方式。六项均在前三项并正确回填，合计 144 次。这里没有交换工具顺序，只检查采集器与实际编辑状态，不作速度或覆盖率比较。

| 输入（光标在末尾） | 保留后文 | 允许的标签 | 预期编辑行 |
| --- | --- | --- | --- |
| `git sw` | 无 | `switch` | `git switch` |
| `iwr -Hea` | 无 | `-Headers` 或 `Headers` | `iwr -Headers` |
| `git sw` | 空格和 `--` | `switch` | `git switch --` |
| `cargo bu` | 无 | `build` | `cargo build` |
| `Get-Ch` | 无 | `Get-ChildItem` | `Get-ChildItem` |
| `cd .\项` | 无 | `项目 文件`，可带 `.\` 前缀和末尾目录分隔符 | `cd ".\项目 文件\"` 或等价单引号 |

初次检查 `b16e6a77` 时，Blueberry 在三个组合的自动和手动入口都会留下未闭合的目录引号。修复后，[真实终端回归](../../tests/direct_terminal.rs)还会在引号内继续选择第二层带空格的子目录，按 Enter 并核对所在目录。另在旧包的独立初装对照组观察到原版 PSCompletions 可以回填别名参数、命令名和路径，缺少命令包的 Git 和 Cargo 留下原文。两种安装方式不能合并统计。

## 公开回归基线

WSL Ubuntu 22.04，Zsh 5.8.1，旧 Next 可执行文件 `a8246654ca50fe0ae79b026926528b3908728ebe63face5883f61a98c1fe4958`。已分别从日常 Zsh、直接入口和无配置入口启动。日常配置能解析 python、conda、ros2、cd、grep。自动提示没有分栏，`py` 未直接显示 python，`conda activate b`、`ros2 ru` 和 `ros2 run demo_no` 在自动及 F6 下都没命中。受控目录中 `cd ./项` 和 `grep --ig` 有候选。以上为可见文本观察，不能据此推断是否正确写入编辑行。
