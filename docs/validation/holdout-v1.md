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

## 公开回归基线

WSL Ubuntu 22.04，Zsh 5.8.1，旧 Next 可执行文件 `a8246654ca50fe0ae79b026926528b3908728ebe63face5883f61a98c1fe4958`。已分别从日常 Zsh、直接入口和无配置入口启动。日常配置能解析 python、conda、ros2、cd、grep。自动提示没有分栏，`py` 未直接显示 python，`conda activate b`、`ros2 ru` 和 `ros2 run demo_no` 在自动及 F6 下都没命中。受控目录中 `cd ./项` 和 `grep --ig` 有候选。以上为可见文本观察，不能据此推断是否正确写入编辑行。
