# Bash 与 Zsh 真实终端同题对照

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

Blueberry 保留原生 Tab，提供独立工作台、中文意图编辑与本地修复。PSCompletions 提供独立的[菜单](https://pscompletions.abgox.com/en-US/docs/module-completion-menu)和[历史排序](https://pscompletions.abgox.com/en-US/docs/sort-completion-items)。本次未对其他平台、第三方脚本能力、命令编辑、诊断或修复做同题实测，不给出综合排名。

## Next 候选版复测

同一天，使用 WSL 中安装的 Linux 二进制副本（提交 `ea68751`）对 [Bash 5.1](next-bash.json) 和 [Zsh 5.8.1](next-zsh.json) 分别复测。两个 Shell 各有 39 道相同的已见题，使用中英文各两轮。Zsh 用 ZLE 小部件读取编辑行，关闭自动候选，比较 F6 和 Tab 手动触发。以下时间单位为毫秒。

| Shell | 工具 | 前三命中 | 回填正确 | 平均按键 | 首行 P50 / P95 | 回填验证 P50 / P95 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bash | Blueberry | 156/156 | 156/156 | 2.13 | 1.78 / 2.21 | 2.43 / 3.06 |
| Bash | PSCompletions | 152/156 | 156/156 | 2.54 | 54.30 / 72.94 | 68.98 / 89.98 |
| Zsh | Blueberry | 156/156 | 156/156 | 2.13 | 1.78 / 2.87 | 2.38 / 3.61 |
| Zsh | PSCompletions | 152/156 | 156/156 | 2.54 | 50.49 / 67.15 | 65.19 / 86.70 |

两种 Shell 下的前三差异仍然只来自 `npm ins`。PSCompletions 的 8.0.6 Fish 脚本注明需要 Fish 4.0+，本机隔离包为 Fish 3.3.1，因此 Fish 只记录 Blueberry 自身结果。此表无法评价双方在 PowerShell 或 Fish 上的相对表现。

## 复现方法

在隔离测试账户中准备 Bash、Python 3.8 以上、git 及两个项目的可执行文件。先从上面的 Gallery 版本页获取 nupkg，验证 SHA-256 为 `2B5D1FC3C12C0951917A01082A8860ADB79F2CF9534E7BF7ACAB26B0D9DC8858`。将其中的原版 `PSCompletions.bash`、`completions/` 和 `bin/linux-x64/` 放到新建的测试目录。给予该目录下两个二进制执行权限。以下命令会通过 PSCompletions 获取官方命令包。先核实来源并在隔离环境使用，因为对照软件的包可能包含脚本。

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
```

对照脚本校验两个 8.0.6 二进制及所选 Shell 桥接脚本的摘要，复制到临时目录再配置语言。来源包的 `.update` 标识、桥接脚本和 Blueberry 的摘要随结果保存。在线目录和包会变动，比较前应先核对版本。脚本不会写入个人配置或历史。
