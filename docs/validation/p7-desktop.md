# 第七阶段 · 图形终端

本地筛查使用[第六阶段同一 GNU 包](p6-installation.md)的 release 可执行文件，提交 `058d1b38`。Ubuntu 24.04 的 Zsh 5.9 在三个真实终端进程中运行。每个进程独享一个 Xvfb 显示器、临时 HOME 和 D-Bus 会话。容器断网，不挂载主机显示器、剪贴板或用户配置。

| 终端 | 宽屏和焦点切换 | 窄屏 | 粘贴中文 | 退出 |
| --- | --- | --- | --- | --- |
| GNOME Terminal 3.52.0 | 通过 | 通过 | 通过 | 通过 |
| Konsole 23.08.5 | 通过 | 通过 | 通过 | 通过 |
| kitty 0.32.2 | 通过 | 通过 | 通过 | 通过 |

- 输入 `git sw`，核对分栏与选中行。打开另一个窗口后切回，用 Tab 填入 `git switch`。Ctrl+C 清空。
- 缩小窗口后输入 `conda env exp`，选中 `export` 并填入。放大后用 Ctrl+Shift+V 粘贴 `grep -n 错误 ./no`，填入 `grep -n 错误 ./notes.txt`。
- 每次用只读 ZLE 探针核对编辑行和光标位置，检查用户命令从未执行。只在确认缓冲区等于 `exit 0` 后发送回车，检查终端返回值。
- 原始截图保存在本地。浅色主题观察到说明偏淡，ZLE 的 256 色转换和窄屏选中行对比度另行修正并复测。

第一次试验的就绪钩子和适配器重名，未能启动采样。随后一次 GNOME Terminal 在 Ctrl+C 后按 Ctrl+D 结束时返回非零；这次没有记录具体状态值。保留该现象，显式退出结果仅说明 `exit 0` 路径。

## 复现

使用独立目录，先核对可执行文件的 SHA-256。镜像需要 Docker 的 Linux 容器支持。以下操作以普通用户运行，输出目录需要允许容器内的 UID 1000 写入。

```bash
docker build -t blueberry-gui-test - < scripts/gui-test.Dockerfile
exe=$(realpath target/release/blueberry)
out=$(mktemp -d)
for term in gnome-terminal konsole kitty; do
  docker run --rm --init --network none --cap-drop ALL \
    --security-opt no-new-privileges --user 1000:1000 \
    -w /tmp -e HOME=/tmp -e PYTHONPATH=/tests \
    -v "$out:/evidence" -v "$PWD/scripts:/tests:ro" -v "$exe:/blueberry:ro" \
    blueberry-gui-test dbus-run-session -- python3 -B /tests/test-unix-gui.py "$term" || exit 1
done
printf '%s\n' "$out"
```

本次使用同一 Ubuntu 基础镜像上的已有测试工具层，额外安装了脚本所需的 X11 和桌面软件。每个 JSON 记录程序和截图的 SHA-256、终端窗口类别、Zsh、字体及 Xvfb 的实际版本。安装时软件源会变化，复现应保留实际包清单。

修改 ZLE 的 256 色映射和窄屏选中行的对比度后，使用 `4a9ad56f` 在相同三个终端上重跑上述流程，三组均通过。复测可执行文件 SHA-256 为 `6c3024506d586f6a0a5fc04fb8a47a8e571af9b0d9f51251c84b96a9682f82b8`。

## `8d656ea7` 的隔离图形终端复测

Ubuntu 24.04 的同一 Xvfb 镜像分别运行 GNOME Terminal、Konsole 和 kitty。[测试脚本](../../scripts/test-unix-gui.py)的七项检查各自通过。复核 9 张本地截图的摘要。kitty 的宽屏分栏显示 `switch` 和 `show` 两项，以及所选分支命令的中文说明和用例。GNOME Terminal 的浅色窄屏把 `export` 和“导出环境定义”放在同一行。Konsole 粘贴 `grep -n 错误 ./no` 后，菜单显示 `notes.txt`。中文粘贴不覆盖真实输入法的组词和候选窗定位。

- 测试镜像 SHA-256 为 `021926b96ac61733f1bce2216ba83fb29b007fcc31045c10483ec50a2b7258e7`。
- GNU 程序 SHA-256 为 `f171d8bddcef59829b0e5a83f01502ccfce8b6c401a59f6aecea74f56fda829d`。

## `26d239d1` 的隔离图形终端复测

[相同流程](../../scripts/test-unix-gui.py)复测 GNOME Terminal、Konsole 和 kitty，分别检查分栏、窄屏、切换焦点、粘贴、回填、取消和退出。三者都通过。核对了 9 张原始截图的摘要。GNOME Terminal 白底宽屏可见 Git 的两项候选、当前项说明及示例，kitty 深色窄屏可见 Conda 单行选项和中文说明。该测试只连接容器自己的 Xvfb，真实输入法组词等项目仍需人工记录。

- 测试镜像 SHA-256 为 `021926b96ac61733f1bce2216ba83fb29b007fcc31045c10483ec50a2b7258e7`。
- GNU 程序 SHA-256 为 `307c7e9a7c781246111a532b0e84889fa43497297aa612f47c49289e0f8a8b65`。

## `401f6e40` 的隔离图形终端复测

[本轮 Next 原包](p7-next.md)用上述 Xvfb 流程在 GNOME Terminal、Konsole 和 kitty 分别通过分栏、窄屏、焦点、粘贴、回填、取消及退出七项检查。核对了 9 张截图的 SHA-256。抽查的 GNOME Terminal 宽屏显示 Git 的 `switch` 和 `show` 两行，右侧为「切换分支」与示例。Konsole 缩至 50 列，仍能看到 `export` 和「导出环境定义」。kitty 粘贴含中文的 grep 命令后显示 `notes.txt` 和「文件」。实机输入法候选窗口仍待确认。

- 测试镜像 SHA-256 为 `021926b96ac61733f1bce2216ba83fb29b007fcc31045c10483ec50a2b7258e7`。
- GNU 程序 SHA-256 为 `100be7c410d5ff8210f444060c7e76a4c7004b583048eb72a9769409b934ef60`。

## 桌面验收记录

在同时拿到同一提交的 Windows 核心 ZIP 和 Linux GNU 原包后，用 Python 3.11 或更新版本在仓库根目录创建一份本机记录。先从可信的构建清单核对两份归档的 SHA-256。把下面的 `windows.zip`、`linux.tar.gz` 和 `COMMIT` 换成实际路径与完整提交号。使用新文件名，避免覆盖旧的失败记录。

```text
python -B scripts/desktop-acceptance.py prepare windows.zip linux.tar.gz COMMIT target/desktop.json
python -B scripts/desktop-acceptance.py check windows.zip linux.tar.gz COMMIT target/desktop.json
```

`prepare` 只读归档、核对内嵌程序、记录摘要，所有检查项初始均为 `null`。手工测试后只把亲自确认的项填成 `true`。失败填 `false`，在 `notes` 保留复现步骤。记录只留本地，删去私人目录、历史、工作区名和屏幕上的个人信息后再考虑分享。

- `desktop` 中 Windows Terminal 和 Windows 版 VS Code 使用 Windows 包。Remote WSL、GNOME Terminal 或 Console、Konsole、kitty 使用 Linux 包。每个终端分别记录干净配置与日常配置。增加其他 Shell 时复制同一终端的行，并写清终端版本、Shell、Shell 版本、语言、输入法和缩放。
- 在未提交的编辑行输入 `git sw`，观察选中行和说明。按方向键、Tab 和 Esc，确认不会误执行。把光标移到已有参数前，在中文输入法中组词、选字，再撤销。检查候选窗位置、右侧内容、光标和菜单，随后用 Ctrl+C 清行。单行和多行粘贴分开试，检查选择复制、字体缩放、窄窗换行、焦点切换与快捷键冲突。进入嵌套程序并退出，检查按键和画面恢复。
- `manual_acceptance` 沿用[发布校验器](../../scripts/verify-release-evidence.py)的安装、Windows 编辑器组合、VS Code 和作者实测字段。填入两款基线程序和独立终端组件的实测摘要。仅外部试用已获豁免。安装、跨行、颜色、原生窗口和中断细项见[实机清单](../v0.5.0-windows-terminal-acceptance.md)。
- `check` 用相同的原包复核记录完整性。版本不符、换包、缺项或失败均会报错。这个检查无法判断人眼实际看到的内容。正式验收另行检查完整的发布证据与伴随终端组件，主分支重新打包后重新实测。

## 仍需人工确认

- Windows Terminal、VS Code、Remote WSL 和 Linux 实机的输入法候选窗口、组词、不同缩放与字体、选择复制、快捷键冲突、鼠标、焦点切换和嵌套程序恢复。
- 在日常环境和干净配置分别记录终端、Shell、输入法、显示倍率、程序摘要与结果。中文粘贴不能证明组词窗口位置正确。
- 发布前以最终包重做检查，保留打开失败、光标偏移和屏幕残留的记录。
