# Blueberry 1.0 验收说明

[1.0.0-beta.3](https://github.com/Drtxdt/Blueberry/releases/tag/v1.0.0-beta.3) 是公开预发布版，沿用两次内部 Beta 的编号，包含未公开的 1.0.0-rc.1 改动。[Beta 验证记录](v1.0.0-beta.3-validation.md)逐项说明已知问题与单次发布范围。稳定版仍为 [0.5.3](https://github.com/Drtxdt/Blueberry/releases/tag/v0.5.3)。以下门槛适用于正式版，见[发布流程](releasing.md)。

## 支持范围

| 环境 | 交付目标 |
| --- | --- |
| Windows x64 PowerShell 5.1，PSReadLine 2.0.0 和 2.4.5 | 逐键菜单、独立入口、显式自动启动、嵌套兼容模式 |
| Windows x64 PowerShell 7，PSReadLine 2.4.5 | 同上，增加 VS Code 集成终端实测 |
| macOS 与 Linux | Bash、Zsh、Fish、pwsh 预览 |
| CMD、Nushell、Xonsh | 实验接口 |

默认使用独立入口和 Unicode 图标。核心 ZIP 可单独安装。增强 Terminal 有独立下载、摘要、安装与回退流程。对旧版使用真实 0.5.3 安装程序验证升级和回退，保留配置、工作台数据、启动选择和已有增强组件。安装脚本仅在首次交互安装时询问是否自动启动。

## 可以复跑的检查

在 Windows 仓库根目录准备好私有编辑器后执行以下命令。交互用例会启动隔离的 ConPTY 会话。

```powershell
cargo test --workspace --locked --lib --test blueberry --test completion_quality --test engine --test providers
cargo test --locked --test terminal_beta --test direct_terminal --test tools_terminal -- --test-threads=1
python -B -m unittest discover -s tests -p 'test_*.py'
python -B scripts/check-release-docs.py
```

[固定样例](../tests/fixtures/completion-quality.txt)包含 Git、PowerShell、Cargo、Node 和 Python 各 25 个任务，每项测试行尾和管道中间两种编辑位置。[路径样例](../tests/completion_quality.rs)另测十组文件和目录，覆盖空格、表情、中文、引号和 Shell 特殊字符。各组前三项命中率须至少 95%，检查替换范围及目标文本。固定集合只能说明这些输入的表现。

- Ctrl+Alt+P 输入 `jcdmzl`、`查看目录内容` 和 `撤销上一次提交但保留修改`，检查命令预览和取消。最后一个操作应显示 `git reset --soft HEAD~1`。它会改变分支指向，仅在本地有父提交且尚未共享的普通提交上考虑执行。验收时只检查填回，随后清空编辑行。
- 每个稳定性任务在独立会话中连续执行 60 次。覆盖中断外部程序、缩放与断开、历史浏览、挂起工具的取消。若 PowerShell 本身退出，须保留宿主退出码，核查 [PowerShell #28299](https://github.com/PowerShell/PowerShell/issues/28299) 相关症状。
- Windows Terminal 和 VS Code 实机确认中文输入法候选、组合输入、粘贴、Tab、Esc、回车、缩放、选择、Ctrl+C 与退出恢复。记录 EXE 摘要、终端及编辑器版本和逐项结果。自动化的 ConPTY 画面不能证明输入法候选窗或屏幕像素正确。

## Beta 验证要点

- 使用原始 PATH 启动。Windows 同时拒绝读取某目录与其父目录的元数据和列表时，检查命令索引状态中的 `excluded_by_acl` 和诊断路径。重新加载时必须重查。可搜索目录的枚举中断、共享冲突及扫描中权限变更仍使完整缓存失效。
- 首次显示提示符后立即输入 `g` 的回显与首帧分别记录。保持新开终端第一次按键与六场景连续编辑两组数据独立。
- 在工作台打开时编辑或原子替换收藏文件，检查菜单刷新。切换目录时不得显示上一仓库的已批准命令包。无文件通知时保留定时检查。
- 确认托管 PSReadLine 只在显式开启自动启动后安装。活动会话中的编辑器仍要保留，停用后新会话应恢复原模块，旧会话退出后可清理上一代编辑器。

## 硬门槛

| 指标 | 采集与判定 |
| --- | --- |
| 启动增量 P50 ≤ 50 ms | 三种编辑器组合 × 两个入口 × 两种缓存状态 × 两批，每批 30 对交替顺序的基准和候选，共 720 对 |
| 首个目标候选 P95 ≤ 8 ms，完整菜单 P95 ≤ 20 ms | 六场景 × 三种组合 × 说明开关 × 两种缓存状态 × 每组 300 次，共 21,600 次。固定输入、可见候选和完整状态必须一致 |
| 导航 P95 ≤ 8 ms | 每次完整查询后删掉夹具编号，等到多行菜单完成再单独计时。从方向键发出到选中相邻目标行。输入变化和旧画面不计 |
| 空闲单核 CPU < 0.5% | 原生 Shell、公开 beta.6、inshellisense 和候选四方对照。每种组合各方至少五个独立 30 秒会话，按进程树原始 CPU 计数复算，每个候选会话都须达标 |

`beta-probe --host-mode direct --transport pipe --samples 1` 仅用于验证采样链路。正式采样使用冻结的 Release 包、原有环境和完整矩阵。只豁免本版的外部试用，维护者实测、真实终端、安装和各项性能要求保留。证据齐备后才可发布正式版。
