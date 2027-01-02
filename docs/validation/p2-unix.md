# 第二阶段 · Bash、Fish 和 Zsh

[第一阶段与最初的备份](p1-zsh.md) · [逐次数据](p2-unix.json) · [正式验收规则](../qualification-1.0.md)

**回退记录**　缩窗压测暴露 Fish 3.3 取消异常，已将 WSL Next 恢复至第一阶段的 `8c2dca1`，原配置、三个启动器和备份经逐一复核。以下安装记录仅描述当时受测的构建。

WSL Ubuntu 22.04 x86_64 实测提交 `f6c14c2`。独立 Next 的 SHA-256 为 `40be05abe841634caba408ef47da50df445046c8cb38ae051a41298bdf724bd2`。该文件由干净的本地检出构建，版本号仍为 1.0.0-beta.3。更新只替换独立 Next 的二进制文件，三个启动器和原配置的摘要保持一致。

## 试用与限制

- 从 `~/.local/opt/blueberry-next/` 启动 `launch-bash`、`launch-fish` 或 `launch-zsh`。启动器使用本机交互配置。输入 `py`、`cond`、`ros`、`cd ./` 或 `grep --ig`，用方向键选择，Tab 填入，Esc 收起。F6 和 F7 分别打开详情和工作台。可通过 `--integration native` 使用原生入口，或在独立配置设置 `[unix]` 下的 `automatic = false` 只保留手动菜单。
- 在 WSL，Bash 的自动显示使用 GNU Readline 模块，Zsh 使用 ZLE。Fish 使用本机的键位与重绘回调。已有按键绑定或特定 Fish 版本的缩写配置会影响自动模式。降级时检查启动提示，保留手动入口。
- 隔离的 Bash 5.1、Fish 3.3.1、3.7 和 4.9.3 各通过 16 组逐键及手动任务，检查原生编辑行、取消、导航后紧接 Tab、撤销、后缀、工作台、隐藏输入和中断。Fish 3.7 来自禁网的 Ubuntu 24.04 容器。Zsh 5.8.1 通过隔离 16 组、日常 14 组。已安装 Next 重进日常 Zsh 后仍可见目标。真实插件与挂载目录下，单次 `python -m pi` 为 46.69 ms，`ros2 launch composit` 为 48.35 ms，仍需优化。
- 独立 PTY 和 tmux 各一次，三种 Shell 的手动和自动模式均通过。工作区 296 项测试和 Clippy 通过。60 轮稳定性、不同用户的 vi 键位、长粘贴和真实桌面体验另列。

## 稳定性首轮

同一包在 WSL 使用独立会话重复执行，每轮均检查手动和自动两种模式。Zsh 完成 60 轮 PTY 和 60 轮 tmux。Bash 在第 47 轮 PTY 自动导航后按 Tab 响铃，未写回预期项，该组停止且未启动 tmux。Fish 完成 60 轮 PTY，第 53 轮 tmux 自动模式缩窄窗口并填回后，Ctrl+C 未能清空编辑行。保留失败结果。后续修订为 Bash 的控制请求增加序号、过滤迟到应答，处理信号中断。Fish 取消时不再等待应答，并在缩放后的插入操作重排提示符。长测重新计数。

第二轮 `ceee467` 在 Bash 的 60 轮 PTY 和 60 轮 tmux 均通过，另注入过期应答确认没有写回。Fish 的 PTY 60 轮通过，tmux 的自动模式在第 1 轮和另一轮测试的第 23 轮仍遇到 Ctrl+C 被忽略。复现时第二次 Ctrl+C 可取消。一次实验中，下一次输入与未清空的旧行连接，触发了隔离的假 Git 命令。原生 Fish 3.3.1 对照 100 次和仅使用原生按键回调的 `cf9caf7` 对照 120 次未复现。后续 Fish 3.x 只用原生按键和重绘回调，不对该版本发送异步通知。上述较快的自动模式数据不能作为新路径的性能证明。

Fish 4.9.3 在保留信号的测试构建上也未通过第 41 轮 tmux 取消测试。现已从所有版本移除这条路径。保留原生撤销、光标移动、隐藏输入、Ctrl+C 和缩放验收，后续仍需优化长粘贴。第二轮的 Zsh 和 Bash 均完成了两组 60 轮。

## 性能筛查

每种模式分别跑冷热命令索引，各 10 对启动、6 种场景各 30 次编辑及导航、1 个独立 30 秒空闲窗口。表内为启动差值中位数和六类场景中最慢的 P95，单位为毫秒。斜杠前后分别是冷、热。首项与完整候选在本组同帧显示。每个空闲窗口测得单核 CPU 0.00%。这是开发筛查，样本量小于正式验收要求。

| 入口 | 启动增量 | 首项及完整候选 | 导航 | 本轮 |
| --- | ---: | ---: | ---: | --- |
| bash-auto | 10.697 / 7.387 | 5.962 / 5.499 | 1.130 / 0.962 | 通过 |
| zle | 9.812 / 10.933 | 7.453 / 5.880 | 3.004 / 3.122 | 通过 |
| fish-auto | 7.515 / 8.564 | 5.790 / 6.338 | 2.013 / 1.867 | 通过 |
| bash | 7.848 / 10.273 | 7.543 / 7.450 | 0.787 / 0.754 | 通过 |
| zsh | 5.164 / 2.399 | 8.053 / 6.034 | 0.861 / 0.851 | 首项超标 |
| fish | 2.391 / 2.945 | 8.754 / 9.074 | 0.798 / 0.785 | 首项超标 |

两组手动失败均为 Git 分支，保留 8 ms 首项门槛。前一版 `cf9caf7` 的 Fish 自动 Cargo 场景冷、热首项和完整 P95 分别为 20.809、21.592 ms，未被安装。已同时保留这次失败和后续调整的逐次数据。

## 复现

```bash
cargo build --release --locked --bin blueberry
exe=./target/release/blueberry
for shell in bash fish; do python3 -B scripts/test-overlay-ide.py "$exe" "$shell"; done
python3 -B scripts/test-zsh-ide.py "$exe"
python3 -B scripts/test-unix-sessions.py "$exe" --repeat 60
python3 -B scripts/test-unix-tmux.py "$exe" --repeat 60
for mode in fish-auto bash-auto zle bash fish zsh; do
    python3 -B scripts/benchmark-unix.py "$exe" "$mode" "target/$mode.json" --batches 1 --pairs 10 --samples 30 --idle-count 1 --idle-seconds 30
done
```

## 回退

仅适用于上述摘要的 WSL Next。在 Bash 子进程中核对并恢复上一次备份。退出增强会话即可回到原 Shell。

```bash
set -e
root="$HOME/.local/opt/blueberry-next"
old=e25af8abddb9451deb85ee4d1b0d396d2f26b2aee1133ca77e9d61f7dedc9231
before="$HOME/.cache/blueberry-cross/saved-next/$old"
current=40be05abe841634caba408ef47da50df445046c8cb38ae051a41298bdf724bd2
printf '%s  %s\n' "$old" "$before" "$current" "$root/blueberry-next" | sha256sum -c
tmp=$(mktemp "$root/restore.XXXXXX")
install -m700 "$before" "$tmp"
mv -T -- "$tmp" "$root/blueberry-next"
```
