# 第六阶段 · 安装和回退

[试用步骤](../linux-package.md) · [Windows 和 WSL 独立入口](../blueberry-next.md) · [逐项依赖和镜像摘要](p6-linux.json)

## 验证的包

这是开发分支快照，版本字符串仍沿用 Beta 3。不能替换公开附件。只有下表列出的提交和文件对应本轮测试。

| 目标 | 提交 | SHA-256 |
| --- | --- | --- |
| Linux x86_64 GNU 压缩包 | `058d1b38` | `36b3ae990f87a39e075284d99377721fb5df39b872d6a921192d9175b52908df` |
| Linux 可执行文件 | `058d1b38` | `eac53a526967dbad7afb24aa8c4f06f93a541b518bf08eeacc95f7958cfa0cc1` |
| Windows 核心包 | `058d1b38` | `fbb9428ae3f7479c39316b669c7ab99ac17fccf12a7770d93970369ab24da5b0` |
| Windows 可执行文件 | `058d1b38` | `cb739015343199d76fe91cea19b8e9402e6fb35df8f7e9a9dad1440078edeba1` |

## Linux 和 WSL

Ubuntu 22.04 下生成的 GNU 包仅直接依赖 libc.so.6、libm.so.6、libgcc_s.so.1。可执行文件使用的最高 glibc 符号版本为 2.34，已验证的最低运行环境为 2.35。两次打包使用相同二进制、通知和提交时间，归档与清单一致。没有验证两个独立工具链产出相同机器码。

| 环境 | glibc | Bash | Zsh | Fish | Python |
| --- | --- | --- | --- | --- | --- |
| ubuntu-22.04 | 2.35 | 5.1.16 | 5.8.1 | 3.3.1 | 3.10.12 |
| ubuntu-24.04 | 2.39 | 5.2.21 | 5.9 | 3.7.0 | 3.12.3 |
| ubuntu-26.04 | 2.43 | 5.3.9 | 5.9 | 4.2.1 | 3.14.4 |
| debian-12 | 2.36 | 5.2.15 | 5.9 | 3.6.0 | 3.11.2 |
| debian-13 | 2.41 | 5.2.37 | 5.9 | 4.0.2 | 3.13.5 |
| arch-20261214 | 2.44 | 5.3.20 | 5.9.2 | 4.9.3 | 3.14.10 |

六个断网容器使用同一份包，非特权用户、临时中文目录、输入输出均为 PTY。每个系统用自带的三种 Shell 和外置的 PowerShell 7.6.6 测试独立入口与常驻启动。每次输入 `git sw` 等到菜单，Tab 后用只读探针核对缓冲区。检查自动启动只加载一次原有配置，非交互脚本不进入菜单。WSL Ubuntu 22.04 另跑了同一脚本，使用独立 Fish 3.3 和 pwsh 7.6.6。在同一 WSL 环境上，Bash、Zsh、Fish 分别通过 60 轮独立 PTY 回归和 60 轮 tmux 回归，包含自动和手动菜单。桌面输入法、焦点和实体键盘另行验收。

[安装验证](../../scripts/test-linux-package.py)会拒绝摘要不符、越界路径、链接、重复成员、文件篡改和权限异常。升级夹具重封装同一程序，产生另一个有效包摘要。模拟在切换链接前强制退出，旧入口仍可用。重试、回退、卸载、重装后，配置、工作台文件和未托管内容均保留。Linux 尚无可对照的早期正式发布包。

Debian 13 自带的 Fish 4.0.2 会在默认插入键同时调用脚本时循环，最小复现只需一个 `self-insert` 和打印编辑行的脚本。修复后改用原生模式重绘回调。Arch 另测了滚动源的 Zsh 5.9.3，固定的 2026-12-14 软件源提供 Zsh 5.9.2。安装测试以可见提示符和编辑器实际回填为准。

## Windows

私有 Next 更新器经过 5.1 和 7 回归，检查旧版和新版 SHA-256，配置无法解析时保持原程序。独立安装与自动启动选择分开。使用真实公开 Beta 3 安装器、核心包和可选终端组件执行升级、回退、再升级、卸载。每次核对受管文件、设置、配置、工作台样本、注册信息、用户 PATH 和临时启动脚本的恢复。另用公开稳定版 0.5.3 和它对应的终端组件完成升级、回退、再升级和卸载。两套测试均使用独立临时目录。旧安装器需要核心包旁的 `.sha256` 文件，CI 会同时下载它。

同一份 `058d1b38` 的核心程序在 Windows PowerShell 5.1 配合 2.0.0 和 2.4.5、PowerShell 7 配合 2.4.5 时，每组 direct_terminal 测试各通过 57 项、忽略 7 项。忽略项包含独立采样项目和供其他测试调用的辅助程序。该结果不替代第七阶段重复稳定性、桌面或性能验收。

## 许可与来源

[归档核对脚本](../../scripts/audit-distribution.py)只读取归档。Fig 2.675.0 的 SHA-512 匹配导入器，许可证文件与仓库逐字节一致。包内 LICENSE 为 MIT，npm 清单标为 ISC，上游差异保留。用两份锁定的 PSReadLine 源码分别核对 License 文件与构建结果。2.0.0 和 2.4.5 的版权文本不同，Windows 通知现已分别列出。ConPTY 1.25.260930003 核对了 NuGet 声明和两个 x64 文件。可选终端核对了程序、补丁许可、上游许可及第三方通知的原始摘要。这些检查用于材料核对，发布前仍需最终包复核。

## 性能边界

`5a4e5230` 的 Debian 13 Fish 4.0.2 筛查用了冷、热各 10 对启动、每场景 30 次编辑与导航，各 1 个独立 30 秒空闲窗口。启动增量中位数为 13.18、12.99 ms。导航 P95 最慢 1.32 ms，两个空闲窗口均为 0 个计时刻度。Cargo 首项和完整菜单 P95 分别在冷、热状态达到 20.78、26.63 ms，超过 8 和 20 ms。WSL 日常 Zsh 的 `python -m pi` 单次观察为 15.17 ms。以上都未计入正式验收。

## 复现

使用干净的 Ubuntu 22.04 源码副本和固定的私有编辑器。构建环境需要 Python、Rust、Git、.NET 8、PowerShell 和 binutils。

```bash
python3 -B scripts/prepare-linux-editor.py
export SOURCE_DATE_EPOCH="$(git show -s --format=%ct HEAD)"
BLUEBERRY_LINUX_EDITOR=1 cargo build --locked --release --bin blueberry
pwsh -NoProfile -File scripts/licenses.ps1 -TargetTriple x86_64-unknown-linux-gnu -OutputPath target/linux-notices.txt
python3 -B scripts/package-linux.py target/release/blueberry target/linux-notices.txt dist/gnu
python3 -B scripts/test-linux-package.py dist/gnu
```

容器的只读挂载、软件源、依赖和 Windows 对照资产见 [CI](../../.github/workflows/ci.yml)。保留下载时的清单和 SHA256SUMS。
