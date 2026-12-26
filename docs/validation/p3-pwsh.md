# 第三阶段 · Linux pwsh 与 Windows 回归

[上一阶段的初测和回退记录](p2-unix.md) · [验收规则](../qualification-1.0.md)

## 试用范围

在 Linux x86_64 的增强会话中，pwsh 7.6 使用随构建校验的私有 PSReadLine 2.4.5。普通 pwsh 的模块、用户配置和启动策略保持原状。用 `blueberry run --integration enhanced --shell pwsh` 启动。方向键会改变高亮和详情，Tab 只回填，Esc 收起菜单，F6 打开手动菜单，F7 打开工作台。退出会话即可恢复原来的 Shell。未包含私有编辑器的构建会提示降级，原生 Tab 不计入逐键通过。

本机 WSL 的专用试用入口为 `~/.local/opt/blueberry-pwsh-preview/launch-pwsh`。它在当前 PATH 没有 pwsh 时使用单独校验的本地测试运行时，仅对子进程生效。停止使用这个入口即可退回原来的 Next。它和之前的 Next 二进制、配置、缓存各自独立，未编辑任何启动文件。

## 本机结果

- 提交 `e6ec4eb1c9a3ba3d3c07f66d46d13b043f14b70e`，Linux x64 release SHA-256 为 `ffd6d652060e0f676a4b151e7a02b3abbecdffca50feb75a2df25042afcecf8d`，内部版本沿用 beta.3。
- 同一文件在 WSL Ubuntu 22.04、断网容器 Ubuntu 24.04 和 Debian 13 上，用 pwsh 7.6.6 通过 [真实编辑行检查](../../scripts/test-pwsh-ide.py)。安装后的入口在隔离 HOME 复测通过。脚本使用测试专用的 F10 读取原生编辑行与 UTF-16 光标。验了 Git、cmdlet、别名、变量名、双引号中的中文目录、表情、管道、撤销、移动、快速导航和窄窗。打断前台 sleep 后可继续编辑，正常退出 23，异常退出 47，无命令重放。
- Windows x64 三组 `direct_terminal` 分别通过 57 项、忽略 7 项、失败 0 项。组合为 Windows PowerShell 5.1 与 PSReadLine 2.0.0 或 2.4.5，PowerShell 7 与 2.4.5。这里统计自动化控制台回归，输入法组词和桌面焦点仍需人工验收。
- 第二阶段重新计数的文件来自 `eaf0f3c8`，SHA-256 为 `34afc2efc0b4796658adc7345d0fe894e6cb4b5f94d7c2d0c14ef2132044dd26`。在 WSL Ubuntu 22.04，Bash 5.1、Zsh 5.8.1 和 Fish 3.3.1 分别完成 60 轮独立 PTY、60 轮 tmux，含自动与手动。额外测试的 Fish 4.9.3 在 tmux 缩放、回填、退格后偶发 Ctrl+C 未清空编辑行。保留回退点，暂不替换日常 Next。
- 以上未覆盖正式性能样本、桌面矩阵、独立题集与第三方对照。早期超标和失败均保留。

## 后续复测及独立 Next

提交 `7145f5c3d913794c404562351f2de92e76d55970` 的 release SHA-256 为 `73003547fc2c1935173a2b61311843222b2783618f201120f5f2e2099b0bb83c`。Linux pwsh 三个目标通过复测。Fish 4 改为在编辑器绑定中读取原生命令行，避免额外运行提示符。早先只修改退格的版本在独立 PTY 的快速输入后仍复现过 Ctrl+C 留行，已弃用。新文件在 Fish 4.9.3 通过完整 60 轮独立 PTY 和 60 轮 tmux，每轮测试自动和手动两种入口。Bash、Fish 3.3、Fish 4.9.3 和隔离的 Zsh 各完成 16 项逐键和手动回填任务，另查错字退格、嵌套读取、撤销和中断。

WSL 的独立 Next 已更新至这个文件。原三个启动器、配置逐个核对相同。备份摘要为 `e25af8abddb9451deb85ee4d1b0d396d2f26b2aee1133ca77e9d61f7dedc9231`，使用[第二阶段的回退步骤](p2-unix.md#回退)时将 `current` 换成本段的新摘要。已安装的 Next 在日常 Zsh 启动配置中完成 14 项任务以及 Conda 切换和恢复。其中单次 `python -m pi` 等待约 51 ms，`ros2 run demo_nodes_cpp talk` 约 30 ms。保留优化任务。

[第二阶段 CI](https://github.com/Drtxdt/Blueberry/actions/runs/50484654411) 的 Bash 和 Fish 自动计时在 `ssbf2` 上中断。Ubuntu 自带的 `grub-mkpasswd-pbkdf2` 也匹配，旧检查固定要求 1/3。现在保留同一输入与系统 PATH，校验三条目标均在可见帧中，并拒绝仍包含 30 条夹具的旧前缀。非模糊任务仍要求三项。注入额外命令的本地冷热小样本均可跑完，Fish 的 Cargo 首项仍超标。没有修改硬门槛或删去失败记录。

## 复测

Linux 需要 .NET SDK 8、Rust、pwsh 7.6、Python 3 和 pyte。私有模块来源与摘要由构建脚本校验。

```bash
python3 -B scripts/prepare-linux-editor.py
BLUEBERRY_LINUX_EDITOR=1 cargo build --locked --release --bin blueberry
sha256sum target/release/blueberry
python3 -B scripts/test-pwsh-ide.py target/release/blueberry
```

Windows 先按 [CI 的编辑器矩阵](../../.github/workflows/ci.yml) 准备指定 PSReadLine，再分别运行 `cargo test --locked --test direct_terminal -- --test-threads=1`。复现时请绑定具体提交和文件摘要。
