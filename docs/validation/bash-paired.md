# Bash、Zsh 与 Fish 真实终端同题对照

2026 年 12 月 16 日，在 WSL 2 的 Ubuntu 22.04 和 Bash 5.1 里，用同一份 120 × 30 PTY 夹具比较两个项目。Blueberry 使用开发分支的 Linux release 本地构建，PSCompletions 使用 [PowerShell Gallery 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6) 的原版 Bash 桥接与 Linux x64 二进制。[逐题记录和包标识](bash-paired.json)包含两边的候选顺序、捕获的编辑行和耗时。

**这 39 道题中，双方最终都能填对。Blueberry 的菜单出现更快，平均少按 0.41 个键。** PSCompletions 的在线目录更大。当天的安装器元数据列出 866 项。Blueberry 的独立离线补全包有 4 个，另有 235 个内置根命令、1,570 个命令上下文。三者统计单位不同。

| Bash 指标 | Blueberry | PSCompletions |
| --- | ---: | ---: |
| 前三项包含目标 | 156 / 156 | 152 / 156 |
| 选择正确行后回填正确 | 156 / 156 | 156 / 156 |
| 每次平均按键数 | 2.13 | 2.54 |
| 触发到读到首行 P50 / P95 | 1.79 / 3.02 ms | 49.41 / 67.72 ms |
| 触发到验证编辑行 P50 / P95 | 2.43 / 4.07 ms | 62.72 / 84.00 ms |

每种语言 39 题，各做两轮，第二轮交换工具顺序。共 156 次观察，只有 39 个独立输入。两种语言下的四次前三差异均来自 `npm ins`。PSCompletions 将 `install` 排在第六位。三个 SSH 任务使用完整短选项，用于验证选项可见和确认时保留原值。两边分别按 F6 和 Tab 触发，按 ↓ 找到目标再确认。计数包括触发、移动和确认，排除共同前缀和检验按键。

脚本用 Readline 绑定读取实际编辑缓冲区，没有提交补全后的命令。测量截止于 PTY 字节到达和行内容校验，未计入人眼阅读和按键思考时间。CJK 字形、桌面输入法、其他 Shell 的延迟与 Lua 扩展质量无法由这批数据判断。中英文均完成回填，说明文字的翻译完整度需另测。

## 迭代过程与限制

首轮 26 题里 Blueberry 漏掉了 `cmake --install`。修正带连字符的子命令解析后，新增 13 题又暴露 `git rev-parse` 和 `ssh -F` 缺失。两处都已补齐。表格记录修正后的回归结果，属于已见题集。对照时 PSCompletions 有对应的包。其官方安装器未找到名为 python、ls、grep 的包，这些命令未纳入对照，也没有据此判断它缺少相关能力。GitHub 仓库的可见性不影响本次已核验的 Gallery 包。

**2026-12-19 复核。** 当时缓存的 866 项目录中，`python3` 声明了 `python` 和 `python3`，`grep@GNU` 与 `grep@BSD` 都声明了 `grep`，还有独立的 `conda` 包。Linux 对照需按实际工具选择对应包，另测原生补全。目录的 SHA-256 为 `0a99576e638c13f9f32c7c5039b452815d04e132e25e3fa46a936ab185c00f41`。这次补充不改变上面 39 题的样本或结果。

Blueberry 保留原生 Tab，提供独立工作台、中文意图编辑与本地修复。PSCompletions 提供独立的[菜单](https://pscompletions.abgox.com/en-US/docs/module-completion-menu)和[历史排序](https://pscompletions.abgox.com/en-US/docs/sort-completion-items)。本次未对其他平台、第三方脚本能力、命令编辑、诊断或修复做同题实测，不给出综合排名。

## Next 候选版复测

同一天，使用 WSL 中安装的 Linux 二进制副本（提交 `ea68751`）对 [Bash 5.1](next-bash.json) 和 [Zsh 5.8.1](next-zsh.json) 分别复测。两个 Shell 各有 39 道相同的已见题，使用中英文各两轮。Zsh 用 ZLE 小部件读取编辑行，关闭自动候选，比较 F6 和 Tab 手动触发。以下时间单位为毫秒。

| Shell | 工具 | 前三命中 | 回填正确 | 平均按键 | 首行 P50 / P95 | 回填验证 P50 / P95 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bash | Blueberry | 156/156 | 156/156 | 2.13 | 1.78 / 2.21 | 2.43 / 3.06 |
| Bash | PSCompletions | 152/156 | 156/156 | 2.54 | 54.30 / 72.94 | 68.98 / 89.98 |
| Zsh | Blueberry | 156/156 | 156/156 | 2.13 | 1.78 / 2.87 | 2.38 / 3.61 |
| Zsh | PSCompletions | 152/156 | 156/156 | 2.54 | 50.49 / 67.15 | 65.19 / 86.70 |

两种 Shell 下的前三差异仍然只来自 `npm ins`。

### Fish 4 复测

2026 年 12 月 17 日在同一 WSL 发行版中，用 [Fish 4.9.3 的独立 Linux x64 二进制](https://github.com/fish-shell/fish-shell/releases/tag/4.9.3)复测了[同一组 39 道题](next-fish.json)。PSCompletions 8.0.6 的桥接脚本要求 Fish 4.0 以上。现有的私有 Fish 3.3.1 保持原样。Blueberry 使用 `4cd68ba` 的 Linux Release 副本。每一轮都更换临时主目录和缓存。两边的计时都从触发键开始，首行以收到候选字节为准，回填计时包括 F10 读取 Fish 的 `commandline -b`。

| Fish 4.9.3 | 前三命中 | 回填正确 | 平均按键 | 首行 P50 / P95（ms） | 回填验证 P50 / P95（ms） |
| --- | ---: | ---: | ---: | ---: | ---: |
| Blueberry | 156/156 | 156/156 | 2.13 | 1.79 / 3.46 | 8.87 / 12.68 |
| PSCompletions | 152/156 | 156/156 | 2.54 | 45.81 / 74.44 | 62.82 / 93.77 |

前三差异同样来自 `npm ins`。按键、回填与上表可按 Shell 分别核对。各批次的构建和测试时间不同，不能用这些数值给 Shell 排快慢。首行出现和实际回填与性能门槛中的首个目标候选、完整菜单和导航分开计量。

同一 Fish 4 环境还单独运行了 `scripts/benchmark-unix.py` 的完整矩阵。120 对启动中最慢一批的 P50 增量为 1.97 ms。3,600 次菜单与导航中，最慢一组的首项和完整菜单 P95 均为 6.58 ms，导航 P95 为 0.34 ms 以内。10 个 30 秒空闲窗口均低于单核 0.5%。其中有 12 次首项超过 8 ms，全部来自 Git 分支，最长 41.19 ms。全量记录保留了这些样本。该组测量只针对 Blueberry。

### Git 分支补全复测

`1ce0677` 改为等到 Git 输出可读再取数据，移除了独立读取线程，Git 退出后只读取仍然可用的字节。使用相同的 Fish、WSL 发行版和默认采样参数复测。下表每个 P95 来自 300 次 Git 查询。每行还有另外五个场景，共计 3,600 次查询与导航。

| Linux 构建 | Git 冷缓存首项 P95 | Git 暖缓存首项 P95 | 全部首项超过 8 ms 的次数 | 最慢首项 |
| --- | ---: | ---: | ---: | ---: |
| `4cd68ba` | 6.06 ms | 6.58 ms | 12 | 41.19 ms |
| `1ce0677` | 4.45 ms | 4.15 ms | 9 | 37.24 ms |

两批的慢样本都来自 Git。两份构建间还有其他改动，这组数据反映各自的整机表现。新版首次采样在第 40 对启动发现多份索引，未完成。复现了慢退出时遗留会话目录的情况。采集器增加退出和目录清理检查后，在新目录从头完成全量采样。计时和阈值保持不变。复测最慢一批启动增量 P50 为 2.11 ms，最慢一组完整菜单及导航 P95 分别为 4.45 ms 和 0.37 ms，10 个独立的空闲窗口均通过。

复测可运行 `python3 -B scripts/benchmark-unix.py ./target/release/blueberry fish fish-metrics.json`。需要 Linux 的 `/proc` 和 PATH 中的 Fish。脚本不会覆盖已有结果。

## 新命令上下文的盲测与修复

第二组[36 道题](../../tests/fixtures/context-quality.txt)在看到结果前固定。涵盖 12 个工具族，包括多级子命令、选项和部分参数。每个 Shell 各 144 次观测，方法同上。首次发现缺口后，另用隔离夹具重复测试，屏蔽真实 Docker 服务，只保留题目、名次和成功回填行。表中列出这份可复核的结果。

| 测试 | Blueberry 前三命中和回填 | PSCompletions 前三命中和回填 |
| --- | ---: | ---: |
| [Bash 修复前](contexts-before-bash.json) | 112/144 | 140/144 |
| [Zsh 修复前](contexts-before-zsh.json) | 112/144 | 140/144 |
| [Bash 修复后](contexts-after-bash.json) | 144/144 | 140/144 |
| [Zsh 修复后](contexts-after-zsh.json) | 144/144 | 140/144 |
| [Fish 4 修复后](contexts-after-fish.json) | 144/144 | 140/144 |

修复前的 Next（`ea68751`）每轮有 8 题没有提供目标项。对照工具每轮有 1 题未在初始可见行里找到目标，输入为 `docker run --na`。这里没有遍历屏幕之外的所有项。**对照工具在新题上的初始覆盖更好。** 补充 [uv 的子命令](https://docs.astral.sh/uv/reference/cli/)、[pip 的缓存选项](https://pip.pypa.io/en/stable/cli/pip/)、[CMake 的帮助和预设选项](https://cmake.org/cmake/help/latest/manual/cmake.1.html)以及 [APT 的依赖与策略查询](https://manpages.debian.org/trixie/apt/apt.8.en.html)后，用本地 Linux Release 复测。Fish 4 只参加了修复后的复测。修复后的结果只反映回归表现。两组结果都不能外推到其他命令。

## 复现方法

在 Linux 或 WSL 中直接执行 `python3 -B docs/validation/audit-unix.py` 可离线复算表格。它校验顺序、语言、题目、工具及包标识、回填、按键数和时间。共享题可从可见项重建排名，上下文题因隐私只保留名次。按键和回填时间只计算成功项，首行时间只计算实际返回候选的观测。

如需重新采集，请在隔离测试账户中准备目标 Shell、Python 3.8 以上、git 及两个项目的可执行文件。先从上面的 Gallery 版本页获取 nupkg，验证 SHA-256 为 `2B5D1FC3C12C0951917A01082A8860ADB79F2CF9534E7BF7ACAB26B0D9DC8858`。将其中的原版 `PSCompletions.bash`、`PSCompletions.zsh`、`PSCompletions.fish`、`completions/` 和 `bin/linux-x64/` 放到新建的测试目录。给予该目录下两个二进制执行权限。以下命令会通过 PSCompletions 获取官方命令包。先核实来源并在隔离环境使用，因为对照软件的包可能包含脚本。

```bash
cargo build --locked --release --bin blueberry
peer=/absolute/path/to/isolated/psc
(
    export HOME="$peer/home" PSCOMPLETIONS_DATA_DIR="$peer/data"
    mkdir -p "$HOME" "$PSCOMPLETIONS_DATA_DIR"
    "$peer/bin/linux-x64/psc" --data "$PSCOMPLETIONS_DATA_DIR" add \
        git cargo npm uv docker pip tmux ssh curl systemctl cmake apt rg
)
python3 -B scripts/compare-bash.py ./target/release/blueberry "$peer" ./paired-new.json
python3 -B scripts/compare-bash.py ./target/release/blueberry "$peer" ./paired-zsh.json --shell zsh
python3 -B scripts/compare-bash.py ./target/release/blueberry "$peer" ./contexts-bash.json --suite contexts
python3 -B scripts/compare-bash.py ./target/release/blueberry "$peer" ./contexts-zsh.json --shell zsh --suite contexts
# fish4 目录内应有已解压、可执行的 fish。
PATH="$PWD/fish4:/usr/bin:/bin" python3 -B scripts/compare-bash.py ./target/release/blueberry "$peer" ./paired-fish.json --shell fish
PATH="$PWD/fish4:/usr/bin:/bin" python3 -B scripts/compare-bash.py ./target/release/blueberry "$peer" ./contexts-fish.json --shell fish --suite contexts
```

本次使用的 `fish-4.9.3-linux-x86_64.tar.xz` 的 SHA-256 为 `8f643d10ad1abb0ef7072764c01ceb5cf61b2d373fda400cf60f0bad69b7e095`。解压后的 Shell 摘要见两份 Fish 记录的 `shell_sha256`。如果复测独立候选版，请将二进制复制为临时目录中的 `blueberry`。直接调用 `blueberry-next` 和 `blueberry-dev` 会选择安装目录内的缓存，脚本会拒绝这两种文件名。

对照脚本校验两个 8.0.6 二进制及所选 Shell 桥接脚本的摘要，复制到临时目录再配置语言。来源包的 `.update` 标识、桥接脚本和 Blueberry 的摘要随结果保存。在线目录和包会变动，比较前应先核对版本。脚本不会写入个人配置或历史。

## Windows 复核

[PowerShell 5.1 和 7 的对照](powershell/README.md)使用 ConPTY 和相同的命令包，单独列出 Windows 上的程序名、别名、两种语言的可见选项和实际回填结果。两个平台的触发方式不同，按键数分开统计。
