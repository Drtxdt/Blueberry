# 第一阶段 · WSL Zsh

[独立入口和操作](../blueberry-next.md) · [验收规则](../qualification-1.0.md) · [逐次性能数据](p1-zsh.json) · [调优前登记](holdout-v1.md)

当前 WSL Next 为 `8c2dca1`，SHA-256 为 `e25af8abddb9451deb85ee4d1b0d396d2f26b2aee1133ca77e9d61f7dedc9231`。进入日常 Zsh 再运行独立启动器，五个前缀和 F6 复查通过。旧版本均有按摘要命名的副本。下文保留早期观测。[第二轮逐次数据](p1c-zsh.json)记录了优化后原包的筛查。

第一次测试对象为开发提交 `2d38b1b` 的 x86_64 Linux release 构建，SHA-256 为 `0d64bf867a66821900c840b27043d29d7587b93f8b0d359b8ba623d28b1370b7`。Ubuntu 22.04 / WSL 2，Zsh 5.8.1，中文界面，Rust 1.94.1。仅供 Next 试用，保留原版本号。此次未发布，未改动 Windows 入口。

## 亲自试用

进入 `~/.local/opt/blueberry-next/launch-zsh`，只键入 `py` 等待菜单。检查选中行、右栏和位置，按 ↓、Tab 后继续输入。再试 `python -m pi`、`conda activate b`、`ros2 run demo_nodes_cpp talk`、`ros2 launch composition comp`、`cd ~/项` 和 `grep --ig`。试用路径需要已有对应的目录。ROS 样例需要已加载包含示例包的工作区。Esc 应保留原输入，F6 可手动打开列表。退出增强会话立即恢复原 Shell。

本机替换前保留旧 Next 的二进制副本，原配置和三个启动器的 SHA-256 逐项一致。可在 WSL 的 Bash 子进程中执行下列命令恢复本次更新前的 Next。脚本先核对两个版本，后续版本已安装时不会覆盖。

```bash
set -e
root="$HOME/.local/opt/blueberry-next"
old=a8246654ca50fe0ae79b026926528b3908728ebe63face5883f61a98c1fe4958
before="$HOME/.cache/blueberry-cross/saved-next/$old"
current=e25af8abddb9451deb85ee4d1b0d396d2f26b2aee1133ca77e9d61f7dedc9231
printf '%s  %s\n' "$old" "$before" "$current" "$root/blueberry-next" | sha256sum -c
tmp=$(mktemp "$root/restore.XXXXXX")
install -m700 "$before" "$tmp"
mv -T -- "$tmp" "$root/blueberry-next"
```

## 真实编辑行

隔离配置的 16 组和作者日常配置的 14 组输入都检查了自动显示、Tab 写回、F6 写回和 Esc 保留原行。通过 ZLE 读取缓冲区和光标，测试文本不提交执行。另测导航、连续输入、光标后方文本、Ctrl+C、切换环境和关闭后恢复。日常配置使用已安装的 Conda 和 ROS 2 Humble，保留历史建议与语法高亮插件。隔离环境覆盖仅有 python3、未加载 ROS、中文空格目录和两套不同的模块。独立 PTY 和 tmux 各一次回归通过。

| 整段输入开始至目标及菜单可见，单次观测 | 隔离 | 日常 |
| --- | ---: | ---: |
| 冷启动后只输入 py | 4.46 ms | 15.58 ms |
| python -m pi | 1.20 ms | 51.39 ms |
| conda activate b | 4.15 ms | 12.19 ms |
| ros2 run demo_nodes_cp | 4.66 ms | 21.21 ms |
| 第一次环境切换后 | 1.72 ms | 88.62 ms |
| 恢复环境后输入 py | 6.00 ms | 73.31 ms |

以上为第一轮观测。改用 ZLE 就绪信号复跑时，日常配置的 `py` 为 361.63 ms，切换环境为 239.46 ms，恢复后为 245.75 ms。另一次经已安装入口从日常 Zsh 嵌套进入，480 ms 内只读到第一个字符，F6 命中。受控筛查没有覆盖这种波动。

切换后隔离测试查找新模块，日常测试输入 pyth 查找 python3。这里的单次时延包括 Shell 收取整段输入的时间。日常配置的首次查询和环境切换仍需优化。桌面终端、输入法、慢远程挂载、长期稳定性和正式全量性能留待单独验证。

## 分阶段性能筛查

冷热缓存各 10 对交替启动，每种缓存下六场景各 30 次编辑及导航，各一个独立 30 秒空闲窗口。受控 PATH，不加载用户配置。P95 用最近秩。首项和完整菜单在同一 PTY 读取中出现时记同一时间。较早的 12 次诊断样本中 Cargo 首项一度达到 13.00 ms，导航达到 9.97 ms。移除 ZLE 对同一多字节数据包的重复匹配后，在上述独立构建重新筛查。

| 指标 | 冷缓存 | 热缓存 | 门槛 |
| --- | ---: | ---: | ---: |
| 启动增量 P50 | 6.88 ms | 9.15 ms | ≤ 50 ms |
| 最慢场景首项 P95 | 5.42 ms | 5.07 ms | ≤ 8 ms |
| 最慢场景完整菜单 P95 | 5.42 ms | 5.07 ms | ≤ 20 ms |
| 最慢场景导航 P95 | 2.50 ms | 2.67 ms | ≤ 8 ms |
| 空闲单核 CPU | 0.00% | 0.00% | < 0.5% |

空闲值表示采样分辨率内未检测到 CPU 计时增量。此处只有阶段筛查，不计入正式排名。初次 [Ubuntu CI](https://github.com/Drtxdt/Blueberry/actions/runs/50474220645/job/155742199590) 未收到括号粘贴信号，未完成编辑器检查。复测改用 ZLE 自身的 line-init 事件，保留原验收项。

## 第二轮原包

先扫描 Linux 本机路径，挂载目录继续在后台更新。Zsh 语法高亮插件判断未完成的简单命令时，避免同步遍历 Windows 挂载路径。限定在检测到对应插件和挂载路径的 WSL 增强会话内。未改变 PATH 和命令解析。

两套任务分别通过 16 和 14 组。日常环境的 `py`、切换后和恢复后单次分别为 6.18、3.95 和 2.81 ms。`python -m pi` 首次为 54.77 ms，`ros2 run demo_nodes_cp` 首次为 32.68 ms。仍需改善首次模块和工作区检索。

| 同口径受控筛查 | 冷缓存 | 热缓存 |
| --- | ---: | ---: |
| 启动增量 P50 | 10.62 ms | 6.51 ms |
| 最慢场景首项与完整菜单 P95 | 4.70 ms | 3.08 ms |
| 最慢场景导航 P95 | 1.89 ms | 1.25 ms |
| 空闲单核 CPU | 0.00% | 0.00% |

[第二次 CI](https://github.com/Drtxdt/Blueberry/actions/runs/50474843312) 发现测试机自带的 python 干扰了仅有 python3 的用例，已隔离该项 PATH。[第三次 CI](https://github.com/Drtxdt/Blueberry/actions/runs/50475572085/job/155746480275) 在 Ctrl+C 后未等到编辑器就绪。上述两套本机实测均检查了真实 Ctrl+C。

## 复现

使用未安装且名称为 blueberry 的文件，确保测试缓存隔离。需要 Zsh、tmux、Python 3、pyte。最后一条仅适用于有上述环境的日常 Zsh，临时子会话会加载用户配置并切换 Conda。

```bash
cargo build --release --locked --bin blueberry
exe=./target/release/blueberry
zsh -df scripts/test-zle-frames.zsh
python3 scripts/test-zsh-ide.py "$exe"
python3 scripts/test-unix-sessions.py "$exe" zsh
python3 scripts/test-unix-tmux.py "$exe" zsh
python3 scripts/benchmark-unix.py "$exe" zle target/p1-screen.json --batches 1 --pairs 10 --samples 30 --idle-count 1 --idle-seconds 30
python3 scripts/test-zsh-ide.py "$exe" --daily
```
