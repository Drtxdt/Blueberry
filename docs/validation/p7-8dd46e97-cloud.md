# P7 · `8dd46e97` 的云端复核

**P7 未通过。** [草稿 PR #8](https://github.com/Drtxdt/Blueberry/pull/8) 的分支提交为 `8dd46e9709c58ae25fada88106e2a5fc316119b8`，临时合并提交为 `514fc999f273c1cb9220332095cc6006b770dcf5`。[本机筛查](p7-8dd46e97.md)单列，以下数据仅适用于本次云端运行。

## 作业与制品

[主 CI](https://github.com/Drtxdt/Blueberry/actions/runs/53126492464) 有 26 项成功、6 项跳过、4 项失败。失败项为 [macOS 核心测试](https://github.com/Drtxdt/Blueberry/actions/runs/53126492464/job/164513561178)、[Fish PTY 与 tmux](https://github.com/Drtxdt/Blueberry/actions/runs/53126492464/job/164513561261)、[GNU 八入口](https://github.com/Drtxdt/Blueberry/actions/runs/53126492464/job/164514492623)和 [PR 汇总](https://github.com/Drtxdt/Blueberry/actions/runs/53126492464/job/164535057576)。[可选 Windows Terminal](https://github.com/Drtxdt/Blueberry/actions/runs/53126492450) 两项通过。

- [作业、制品和交互检查](p7-8dd46e97-ci.json)记录两个工作流的全部作业、逐轮检查和用于复算的 14 份 ZIP，共 12,284,286 字节。核对所属提交、大小、SHA-256 与压缩包成员。另有未用于这组复算的制品。
- [macOS 库测试](p7-8dd46e97-macos.json)通过 180 项，失败 1 项。在替换另一项请求以前，`replacing_a_project_fill_keeps_unrelated_watched_results` 未命中预期的缓存。此前排空通知只读出通道，工作线程仍可收到待处理的失效标记。没有跟踪本次云端的失效事件，具体触发因素未证实。
- [Windows 打包](https://github.com/Drtxdt/Blueberry/blob/8dd46e9709/.github/workflows/ci.yml#L923-L928)依赖核心矩阵，[评审对照](https://github.com/Drtxdt/Blueberry/blob/8dd46e9709/.github/workflows/ci.yml#L97-L100)另依赖打包。本轮这两项跳过。没有本轮云端的 Windows 发布包、启动、热编辑、分段计时或关闭分层编译的对照结果。不能用其他提交的数据补入。

## GNU 包、安装与 ROS 2

[六个 Linux 安装环境](p7-8dd46e97-install.json)核对 Ubuntu 22.04、24.04、26.04，Debian 12、13 和 Arch 固定快照。归档 SHA-256 为 `3d0073b93060ebbb1e546a73426536e022baa6f06a0c4f6300e36f8e44054d57`。四种 Shell 的独立入口、显式自动启动、普通交互和非交互检查通过。另有升级、中断恢复、回滚、卸载、重装和数据保留检查。

[ROS 2](p7-8dd46e97-cloud-ros.json) 三个环境通过。按 Humble、Jazzy、Lyrical 顺序，从空域切回后观察到话题用时 731、834、872 ms，取消后再次观察为 736、833、875 ms。保留[上一轮 Jazzy 切回缺项](p7-e2d6367c-cloud.md)。

## Fish 自动模式

[系统 GNU 八入口与独立 Fish](p7-8dd46e97-gnu.json)使用同一 GNU 包。系统组七个入口通过，Fish 3.7.0 自动入口有八格首项超限，完整菜单和导航均达标。独立 Fish 4.9.3 两个入口通过，自动 Cargo 冷暖首项分别为 6.1919 和 6.2417 ms。

[另一个 PTY 作业](p7-8dd46e97-pty.json)使用 Fish 3.7.0-1。手动通过。自动入口除八格首项外，Cargo 冷暖完整菜单也超限。下表为两项作业超限场景的首项 P95，单位为 ms。

| 场景 | GNU 冷 | GNU 暖 | PTY 冷 | PTY 暖 |
| --- | ---: | ---: | ---: | ---: |
| Git | 11.705 | 11.568 | 12.759 | 12.370 |
| Cargo | 19.298 | 19.101 | 20.595 | 20.825 |
| JS | 10.128 | 10.480 | 11.456 | 11.274 |
| 路径 | 8.455 | 8.490 | 9.360 | 9.480 |

- 独立 Fish 手动 F6 到达绑定的 300 次热输入 P95 为 0.7295 ms，没有单次超过 8 ms。30 次预热里有 24 次超过 8 ms，P95 为 32.7058 ms。原生空绑定热输入 P95 为 0.6697 ms，1/300 次超过 8 ms。单独的自动 Cargo 回显和首项各 100 次，P95 为 5.303 和 5.578 ms。
- [环境变化、大目录和 pwsh 空闲](p7-8dd46e97-changes.json)分开记录。Fish 自动的大目录首次、重复峰值为 20.705、18.206 ms。pwsh 另做 12 组空闲诊断，按进程树计数和实际经过时间复算，单核最高 0.0667%。

## 终端稳定性

四项 Windows 终端检查各完成 60 轮。Bash、Zsh 和 Fish 均核对 PTY 与 tmux 的执行顺序和计数。Fish 的交互轮次和性能结论分别保留。云端 Ctrl+C 的 60 轮完成，本机 [7.7.0](p7-c93d3629.md) 和 [7.7.1](p7-050fe6e6.md) 的退出仍是阻塞。2027-01-01 11:48 UTC 复核时，[上游问题](https://github.com/PowerShell/PowerShell/issues/28299)和[修订提案](https://github.com/PowerShell/PowerShell/pull/28300)均开放。

[可选终端](p7-8dd46e97-host.json)六个会话各有 26 帧。缩至 40 列的瞬间，子控制台有三帧未显示完整输入。7.6.11 配 2.4.5 的 pipe、5.1 配 2.0.0 的 pipe、5.1 配 2.4.5 的 OSC 光标依次为 `[15, 1]`、`[0, 0]`、`[15, 1]`。36 帧稳定画面和 84 帧边界检查通过。实体桌面、输入法及作者验收待完成。
