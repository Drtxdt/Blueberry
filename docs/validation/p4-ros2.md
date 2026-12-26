# 第四阶段 · ROS 2 工作区和实时发现

## 试用和回退

在已加载 ROS 2 工作区的 WSL 里启动 `~/.local/opt/blueberry-next/launch-zsh`，输入 `ros2 run demo_nodes_cpp talk` 或 `ros2 launch composit`。前者需要安装对应示例包。上下键切换，Tab 只回填，Esc 取消。可按 F6 打开手动菜单。切换工作区后无需重开终端。

独立 Next 对应 `27cecc24f496e44750178d58a4bd4a5acb07c9d5`，SHA-256 为 `e1447da4423bc82537bc6cd380ef701d0cea22af0a4961bc7913e2ed5f70563e`。内部版本仍为 beta.3。上个文件已备份为 `73003547fc2c1935173a2b61311843222b2783618f201120f5f2e2099b0bb83c`。按[回退步骤](p2-unix.md#回退)把 `current`、`old` 分别替换为上述当前和上个摘要。已核对原配置及三个启动器没有变化。Beta、Dev 和用户的启动脚本未修改。

## 权限和数据范围

- 默认只读当前环境的 ament 索引、可执行程序、launch 文件和接口。上层工作区的同名包覆盖下层。不会代用户运行 setup、包代码或工作区里的 Python 模块。
- 实时发现默认关闭。在工具设置中选中 ros2 后按 F6 切换，或在独立配置中设置 `[tools.ros2]` 的 `live_discovery = true`。配合 `resources = "manual"` 可限定为手动菜单，关闭实时发现后本地功能仍可用。测试期间未替用户开启。
- 开启后访问当前 ROS 域，可能发出网络流量。仅支持 Linux 上已加载的系统 Humble、Jazzy 和 Lyrical。使用系统 Python 的隔离模式和临时 rclpy 节点，不启动守护进程。保留域、发现范围等设置，不加载自定义 DDS 配置。检测到安全策略或不兼容的配置时停用实时查询。
- 自动与手动查询共享一个后台工作线程，缓存两秒。环境或配置变化后取消旧查询，忽略迟到结果。子进程限时两秒，输出上限 256 KiB。会话内诊断记录资源类型、状态、耗时、数量及刷新结果。超时后如有[阶段记录](p7-ros.md)还会显示最后阶段及其开始时间。不会记录话题名、节点名或输入内容。实时查询与本地菜单分别计时。

## 实测

[逐次记录和早期失败](p4-ros2.json)包含文件摘要、按资源分开的耗时和离线菜单样本。实时测试使用 Bash PTY 的真实编辑行，启动临时发布者、服务和独立监听者。每个目标只查询一次。原生 ROS 预检单列，包括 WSL 首次未找到发布者的记录。

| 环境 | 覆盖 | 结果 |
| --- | --- | --- |
| WSL Ubuntu 22.04，Humble | 话题、节点、服务、真实动作服务 | 通过 1 轮 |
| Ubuntu 22.04，Humble | 话题、节点、服务 | 断网容器通过 2 轮 |
| Ubuntu 24.04，Jazzy | 话题、节点、服务 | 断网容器通过 2 轮 |
| Ubuntu 26.04，Lyrical | 话题、节点、服务 | 断网容器通过 2 轮 |

每轮验证默认无请求、域 71 与 72 互相隔离、等待中关闭、手动菜单打开时撤销、节点退出和安全策略下的回退。只含管理服务的场景由独立的时序回归覆盖。三个精简镜像没有动作接口包，未计动作服务通过。实时候选的成功查询耗时 776–1820 ms，含空图等待。取消中的请求在 123–124 ms 左右丢弃，触发取消前脚本主动等待 120 ms。无超时。超时与中断另由子进程测试覆盖。

早期 `fef862a` 在 Jazzy 手动发现未找到目标话题。换成直接观察图后，`bfe132d` 在 Lyrical 的第二轮仍漏掉服务。两个进程都曾返回 ready。现在对就绪状态和回填后的实际文本分别断言。新增可重复的延迟到达测试，防止管理服务比应用服务先出现就提前结束。

同一文件在 Bash、Zsh、Fish 3.3.1、Fish 4.9.3 各完成 22 项隔离回填。WSL 日常 Zsh 的 14 项及 Conda 切换、恢复通过，已装入口另测一次。日常 Python 模块首查分别约 52 和 63 ms，需继续优化。pwsh 7.6.6 在 WSL、Ubuntu 24.04 和 Debian 13 的实际编辑行通过。Linux Clippy 及选定工作区测试 273 项通过。未覆盖真实桌面输入法、所有系统发行包和正式性能样本。

## 本地性能筛查

在 WSL Ubuntu 22.04 上按[第二阶段方法](p2-unix.md)对上述发行构建测量。每个缓存状态 10 对启动，每场景 30 次编辑和导航，一次 30 秒空闲。表中给出冷 / 热数值，菜单列取 6 类场景中最大的 P95。空闲 CPU 在计时精度内均为 0%。这些样本不替代正式验收。

| 自动入口 | 启动增量 P50，ms | 首项 P95，ms | 完整菜单 P95，ms | 导航 P95，ms |
| --- | --- | --- | --- | --- |
| Zsh | 8.371 / 6.831 | 3.835 / 3.805 | 3.835 / 3.805 | 1.441 / 1.457 |
| Bash | 7.916 / 7.612 | 3.606 / 3.277 | 3.606 / 3.277 | 0.530 / 0.600 |
| Fish 3.3 | 9.744 / 11.213 | **18.071 / 19.730** | 18.071 / 19.730 | 0.992 / 0.978 |

Fish 首项超过 8 ms，第三阶段 CI 的 Fish 3.7 也在 Cargo 超过 20 ms。均保留为失败。Linux pwsh 初次试计时未通过热索引校验。发现启动期间的父进程 PATH 和实际 PATH 依次写入同一个缓存，待修复和复测。Windows 的正式性能测试、盲测和第三方对照待完成。

## 复测

使用带 Python 3、Docker、Rust 和 .NET SDK 8 的 Linux x86_64。先按[第三阶段](p3-pwsh.md#复测)准备编辑器。镜像摘要见[矩阵脚本](../../scripts/test-ros2-matrix.sh)。仅在独立测试域运行原生测试。

```bash
BLUEBERRY_LINUX_EDITOR=1 cargo build --release --locked --bin blueberry
python3 -B scripts/test-ros2-settle.py
bash scripts/test-ros2-matrix.sh target/release/blueberry
python3 -B scripts/test-zsh-ide.py target/release/blueberry
python3 -B scripts/test-overlay-ide.py target/release/blueberry bash
python3 -B scripts/test-overlay-ide.py target/release/blueberry fish
```

[第三阶段 CI](https://github.com/Drtxdt/Blueberry/actions/runs/50493491714) 在 Ubuntu 24.04 从源码准备 PSReadLine 时遇到文件名大小写问题。`02df00e` 将两个固定版本的根许可改为直接从校验后的归档按原名读取。Windows 本地重建的两个文件与各自的上游摘要一致。待 Linux CI 复核。
