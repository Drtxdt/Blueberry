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

## 复测

Linux 需要 .NET SDK 8、Rust、pwsh 7.6、Python 3 和 pyte。私有模块来源与摘要由构建脚本校验。

```bash
python3 -B scripts/prepare-linux-editor.py
BLUEBERRY_LINUX_EDITOR=1 cargo build --locked --release --bin blueberry
sha256sum target/release/blueberry
python3 -B scripts/test-pwsh-ide.py target/release/blueberry
```

Windows 先按 [CI 的编辑器矩阵](../../.github/workflows/ci.yml) 准备指定 PSReadLine，再分别运行 `cargo test --locked --test direct_terminal -- --test-threads=1`。复现时请绑定具体提交和文件摘要。
