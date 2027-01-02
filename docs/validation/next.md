# Blueberry Next 的实测与复现

[中文介绍](../../README.md) · [English](../../README.en.md) · [独立安装](../blueberry-next.md) · [验收规则](../qualification-1.0.md)

## 哪些任务更省事

| 使用场景 | 观察 | 适用范围 |
| --- | --- | --- |
| 在 PowerShell 里选子命令 | Next 自动出现，选择后按 Tab。PSCompletions 8.0.6 在测试配置下用 Tab 打开菜单 | [79 道输入](powershell/README.md)中，成功项平均操作 1.08 和 2.33 键。共同前缀、读屏和测试按键不计 |
| 从 Bash、Zsh 或 Fish 手动打开菜单 | 两边都能正确填回 39 题。Next 把 `npm ins` 的目标放进了前三 | 每种 Shell 有 156 次观察。四次前三命中差距来自同一题。Fish 对照用 4.9.3，Zsh 对照关闭自动提示 |
| 处理不熟悉的命令 | [新加的 36 道题](bash-paired.md)中，对方在 Bash、Zsh 各正确回填 140/144，Next 为 112/144 | 修复嵌套命令解析与规格后，Bash、Zsh、Fish 的已见题复测为 144/144。该结果只说明回归是否通过 |
| 修改复杂参数 | Next 能单独改 `-p 8080:80` 中的主机端口，用预览核对其他字段。中文向导和拼音检索在英文界面也能用 | 见下方实录。未在对照软件验证同等操作 |
| 中英文切换 | 对照两边分别在中英文环境测试。Next 可给单个工具设置语言 | 读屏检查了目标行和回填。未对两边的译文质量打分，用户自定义内容及外部程序的原文会保留 |
| 配置补全包 | [2026-12-16 的目录快照记录](bash-paired.md)中，对方在线目录列出 866 项，支持脚本扩展。Next 提供 4 个独立离线包和内置的声明式规格 | 对方的独立包选择更多。Next 适合需要离线安装、校验和回退的环境。目录项、根命令和上下文的计数口径不同，安装耗时未做配对测量 |

以上观察使用 [PowerShell Gallery 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6)。第三方包按测试时的版本和摘要固定。真实编辑器的回填文本是判定依据。只查初始可见区的目标名次，不遍历后续滚动页。[旧版 PowerShell 7 对照](https://github.com/Drtxdt/Blueberry/tree/d330357c50a5228dad06895885cc172119a8a4f8/docs/validation/powershell)中，对方有一次未按时显示 `uv ru` 候选，旧表保留该次未命中。本轮使用 Next `18f1fab`，两代 PowerShell 都未复现这次超时。

### 离线复核对照结果

从仓库根目录执行。无需安装对照软件、联网或读取个人配置。重新采样的依赖、隔离条件及版本信息分别见 [ConPTY 说明](powershell/README.md)和 [Unix PTY 说明](bash-paired.md)。

```powershell
python -B docs/validation/powershell/audit.py
python -B docs/validation/powershell/paired_timing.py
```

```bash
python3 -B docs/validation/audit-unix.py
```

PowerShell 计时只取双方都能首选命中且会改变输入的 56 题，从发送共同前缀到看到首项和回填。Unix 从触发菜单开始计时。两个实验都在获取编辑行后核对内容，未测量显示器刷新或用户选项阅读时间。各自的计时表和原始记录见上面两份说明。这里的短输入对照与产品的六场景热查询分别判定。

## 复现两段终端演示

[中文 GIF](../assets/blueberry-next-zh.gif)和[英文 GIF](../assets/blueberry-next-en.gif)均来自 `a7fd2ad` 的 WSL Ubuntu 22.04，使用 Bash 和 104 × 18 的私有 tmux 窗格。用 `18f1fab` 重新采集后，两段共 22 帧的 `frames.json` 与原始输入逐字节相同。菜单来自真实终端的文本和颜色。动画增加了按键提示，按阅读需要调整了停留时间。临时 HOME、测试提示符和 Git、Docker 替身用于隔离演示，捕捉到命令提交会中止采集。

在项目根目录用 Linux 构建和安装有 tmux 的环境运行。输出目录需要是新目录。

```bash
cargo build --locked --release --bin blueberry
python3 -B scripts/capture-next.py ./target/release/blueberry zh-CN target/demo-zh
python3 -B scripts/capture-next.py ./target/release/blueberry en-US target/demo-en
```

检查每个目录里的 11 份 ANSI 画面和 `frames.json`。复现 GIF 时，把这两个目录交给装有 PowerShell 7、FFmpeg、Cascadia Mono、微软雅黑 UI 和 Segoe UI 的 Windows 主机。在仓库根目录运行以下命令，字体版本可能影响输出。

```powershell
pwsh -NoProfile -File scripts/render-next.ps1 -Directory target/demo-zh
pwsh -NoProfile -File scripts/render-next.ps1 -Directory target/demo-en -English
```

每个目录将生成一份 `demo.gif`。渲染脚本只针对这两段演示使用的字符宽度和颜色格式。

## 验收范围

- [补全、命令编辑和修复回归](../../tests)使用固定输入。内置目录含 237 个根命令、1,618 个不同的上下文。展开共享选项后，有 1,618 行命令、5,189 行选项和 442 行枚举值，共 7,249 行。内置说明与详情经过英文界面下的汉字残留检查。相同选项在不同上下文会重复出现。
- 155 个向导是四种 Shell 的合计，部分命令限特定平台。历史排序需显式开启。第三方声明不能执行脚本。菜单内确认只写入编辑行，普通 PowerShell 编辑行的 Enter 保持原生行为。
- Windows Terminal 和 VS Code 还需维护者在桌面确认中文输入法、失焦与恢复、主题对比度和宿主快捷键冲突。终端字节、编辑缓冲区或截图无法代替这些操作。macOS 保留预览。

### 复核功能回归

在仓库根目录按[构建说明](../blueberry-next.md)准备好目标平台的依赖，运行下面两条命令。每次复测都使用合成输入，不把真实报错或历史发到远端。

```bash
cargo test --locked --workspace --lib
cargo test --locked --test completion_quality --test unix_quality --test command_edit --test quick_fix --test spec_sdk --test providers
```

| 项目 | 怎么计数 | 如何判定 |
| --- | --- | --- |
| [PowerShell 补全](../../tests/completion_quality.rs)和 [Unix 补全](../../tests/unix_quality.rs) | PowerShell 125 题分别测行尾和行中。Unix 每种 Shell 测 224 题。合计 922 个组合，另有路径夹具 | 工具族分别要求前三命中率 ≥ 95%，检查回填后管道、引号和光标右侧文本 |
| [命令局部编辑](../../tests/command_edit.rs) | 四种 Shell 每种 200 组，共 800 组 | 预览必须与整行期望值相同，包括原始的空格和未改参数 |
| [中文意图](../../src/hub/intent.rs) | [300 条查询](../../tests/intent_cases.txt)，在 PowerShell 向导视图下测试 | 按工具族要求前三命中率 ≥ 95%。额外检查起点参数 |
| [本地修复](../../tests/quick_fix.rs) | 50 条通用规则，另有 50 条在 Bash、Zsh、Fish 下验证 | 正例、命令不符、缺少证据或无关错误，检查不可信文本不会进入修复命令 |
| [补全包](../../tests/spec_sdk.rs) | 内置包和两版临时规格 | 覆盖启停、升级、冲突、摘要、来源失效、回退与改动保护 |

### 复核真实终端

在 `18f1fab` 的本机测试中，Windows PowerShell 5.1 与 PowerShell 7 的独立入口都通过了原生回填和中断恢复检查。7.6.10 的外部程序中断回归连续通过 60 轮。WSL Ubuntu 22.04 的 Bash 5.1、Zsh 5.8 和 Fish 3.3 各跑完了 60 轮独立 PTY 和 60 轮 tmux。Windows CI 还使用不同的 PowerShell 补丁版本。不同机器的结果分别记录在[开发分支的 PR](https://github.com/Drtxdt/Blueberry/pull/8)。

在 WSL 或 Linux 环境准备 Bash、Zsh、Fish 和 tmux。在新目录保存测量输出，每种入口单独执行。需要看到自己的结果时，可先只运行一个入口。

```bash
cargo build --locked --release --bin blueberry
exe=./target/release/blueberry
python3 -B scripts/test-unix-sessions.py "$exe" bash zsh fish --repeat 60
python3 -B scripts/test-unix-tmux.py "$exe" bash zsh fish --repeat 60
out=$(mktemp -d)
for entry in bash zsh zle fish
do
    python3 -B scripts/benchmark-unix.py "$exe" "$entry" "$out/$entry.json" || break
done
```

Windows 独立入口分别在 5.1 / PSReadLine 2.0.0、5.1 / 2.4.5 和 7 / 2.4.5 下运行。自动入口在 CI 隔离的配置中测量。使用 [Windows 原始验收规则](../qualification-1.0.md)和 [CI 工作流](../../.github/workflows/ci.yml)核对入口、版本、测试环境和安装恢复记录。带诊断的批次单列，避免计入正式成绩。

[5.1 的一次入口诊断](https://github.com/Drtxdt/Blueberry/actions/runs/50071779863/job/154402537501)中，系统模块目录在预热期间变化，未产生有效的暖索引，宿主配置恢复成功。现在只在诊断模式下，遇到该准备阶段的完整扫描变化记录（`inventory_changed`），同时没有采样文件或跟踪数据时，用新的临时索引重试一次。两次日志都会保留，诊断汇总里的 `repeated_preparations` 记录涉及的入口。正式批次与时间上限保持不变。

- 启动以增强和普通 Shell 的首次可输入时间差为准，冷暖各两批，每批 30 对并交替先后。每批 P50 须 ≤ 50 ms。冷暖指应用索引，操作系统文件缓存不清空。
- 热补全按场景和缓存状态分别统计，每组 300 次。首项和导航 P95 各 ≤ 8 ms，完整菜单 P95 ≤ 20 ms。首次唤起单独记录。手动入口以触发键开始计时，ZLE 自动入口以输入开始计时。
- 每个入口至少五个独立 30 秒空闲窗口，每个窗口进程树的单核 CPU 均须 < 0.5%。Windows 四方对照和编辑后立即空闲的附加压力测量分别列出。保留有效的超限结果。
