# 第七阶段性能记录

## 第一轮，安装包 `058d1b38`

本地开发筛查使用[第六阶段安装包](p6-installation.md)，不是正式发布结论。WSL 运行时主机也在开发和测试，未独占机器。完整原始日志仅保存在本机。后续版本重新采集，保留此轮失败。

### WSL 2

Ubuntu 22.04.5 x86_64，内核 5.15.167.4，临时 HOME，中文界面，120 × 30 的 xterm-256color PTY。按表中顺序串行运行，前四行自动，后四行 F6。冷、热指 Blueberry 命令索引。每个状态两批各 30 对启动，基线和增强交替先后。每状态按命令、Git、Cargo、npm、路径、模糊查询顺序每场景 300 次热编辑与导航，5 个独立 30 秒空闲窗口。

下表取各批或各场景中最大的分位数和最忙的单个空闲窗口，时间单位为毫秒。共 960 对启动、28,800 次热编辑和同数导航、80 个空闲窗口。要求每批启动增量 P50 ≤ 50，每组首项 P95 ≤ 8、完整菜单 P95 ≤ 20、导航 P95 ≤ 8，每个窗口单核 CPU < 0.5%。同一帧收到首项与完整候选时两项观测相同。

| 模式 | Shell | 启动 P50 | 首项 P95 | 完整 P95 | 导航 P95 | 单核 CPU % | 结果 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| bash-auto | Bash 5.1.16 | 12.674 | 3.969 | 3.969 | 0.582 | 0.000 | 通过 |
| zle | Zsh 5.8.1 | 10.649 | 4.977 | 4.977 | 1.971 | 0.000 | 通过 |
| fish-auto | Fish 3.3.1 | 15.853 | 32.397 | 32.397 | 1.562 | 0.000 | 未通过 |
| pwsh-auto | PowerShell 7.6.6 | 17.643 | 5.162 | 5.162 | 2.165 | 1.732 | 未通过 |
| bash | Bash 5.1.16 | 5.872 | 7.182 | 7.182 | 0.772 | 0.000 | 通过 |
| zsh | Zsh 5.8.1 | 2.548 | 5.035 | 5.035 | 0.505 | 0.000 | 通过 |
| fish | Fish 3.3.1 | 2.691 | 6.351 | 6.351 | 0.550 | 0.000 | 通过 |
| pwsh | PowerShell 7.6.6 | 18.207 | 59.615 | 59.615 | 0.654 | 2.065 | 未通过 |

- [分组汇总](p7-wsl-first.json)保留两种索引、各场景、每批启动和每个空闲窗口。校验器复算后以状态 1 退出。Fish 自动入口最慢的是 Cargo，冷、热索引 P95 分别为 32.397 和 22.461 毫秒。
- pwsh 手动入口的 Git 在两种状态分别为 59.615 和 57.217 毫秒。pwsh 自动与手动入口各 10 个空闲窗口全部超标。单独跟踪可见两种入口和原生 pwsh 都会在输入结束后继续分层编译。原生测量仅用于诊断，未从 CPU 读数中扣除。
- 这里没有计入真实桌面组词、低速文件系统、日常配置或独立题集。[桌面记录](p7-desktop.md)与[对照记录](p7-comparison.md)单列。

在 GNU/Linux 仓库根目录执行以下步骤。将 `bundle` 设置为本轮原包，`exe` 指向从中解出的程序。保证四个 Shell 位于 PATH，安装 pyte。新建目录以免覆盖原始记录。个别超时或超标不应终止剩余入口的采集。

```bash
out=$(mktemp -d)
for mode in bash-auto zle fish-auto pwsh-auto bash zsh fish pwsh; do
  python3 -B scripts/benchmark-unix.py "$exe" "$mode" "$out/$mode.json" \
    --bundle "$bundle" --rig wsl-01 > "$out/$mode.log" 2>&1 || echo "$mode failed"
done
python3 -B scripts/verify-unix-benchmarks.py "$bundle" \
  --sha256 36b3ae990f87a39e075284d99377721fb5df39b872d6a921192d9175b52908df \
  --commit 058d1b385b848ccdb4ff15d52e4a4d80992c56c0 \
  "$out"/*.json
```

### Windows x64

使用同提交的本机 Windows 核心包和锁定的原生编辑器。每组 10 对启动。每个编辑器组合按说明开关、缓存命中与未命中和六个场景拆分，每格 30 次热查询和导航。共 30 对启动和 2,160 次热查询及导航。下表为毫秒，P95 列取每组最慢一格，独立复算首项和导航，未将短跑写为完整验收。

| PowerShell | PSReadLine | 启动增量 P50 | 首项 P95 | 完整 P95 | 导航 P95 |
| --- | --- | ---: | ---: | ---: | ---: |
| 5.1.26100.9818 | 2.0.0 | 44.358 | 4.198 | 4.265 | 0.868 |
| 5.1.26100.9818 | 2.4.5 | 16.087 | 3.839 | 3.921 | 0.683 |
| 7.7.0 | 2.4.5 | 41.742 | 4.235 | 4.305 | 5.767 |

- 用 [run-editor-matrix.ps1](../../scripts/run-editor-matrix.ps1) 和 `-Samples 30 -StartupPairs 10 -ContinueOnGateFailure` 采集，固定 Executable 和 Probe 为同一个经摘要核验的文件。复算读取每份热编辑报告的 `scenarios`，对 `cache_hit` 和 `cache_miss` 中的 `first_candidate_menu`、`complete_candidate_menu` 和 `navigation` 分别取 P95。
- PowerShell 7.7.0、PSReadLine 2.4.5 按 [repeat-rust-test.ps1](../../scripts/repeat-rust-test.ps1) 复跑原生程序运行中 Ctrl+C、菜单缩放及断开、空行历史恢复、外部帮助超时四项，各 60 次全部通过。仅覆盖这些终端场景。
- [正式验收](../qualification-1.0.md)仍要求规定的原包、720 对启动、21,600 次热查询及导航、60 个独立空闲窗口及人工记录。
