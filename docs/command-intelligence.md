# 在 PowerShell 里编辑、解释和排查命令

本页适用于命令智能开发分支。[English](command-intelligence.en.md) · [规格贡献指南](spec-sdk.md) · [验收记录](validation/command-intelligence.md)

## 看懂参数和回填范围

在 Next 开发版输入以下片段，停在末尾看候选和参数格式。把光标放到管道前也能试，回填只替换编辑中的词。

| 输入 | 预期效果 |
| --- | --- |
| `python -X dev -m http.server --dir` | 补成 `--directory`，随后可选目录 |
| `python -m pip show --iso` | 在 pip 的 show 参数里找 `--isolated` |
| `conda run --li` | 显示输入的拼法 `--live-stream`，选中后不重复推荐别名 |
| `Sort-Object -Top 5 -Bot` | PowerShell 7 已选 Top 时排除冲突的 Bottom |
| `Get-Item -lp` | PowerShell 7 保留 `-lp`。5.1 开启模糊匹配时提供 `-LiteralPath`，两版都可用 `-PSPath` |
| `Get-Item -ea:Si` | 保留别名和冒号，补成 `-ea:SilentlyContinue` |
| `git restore --pathspec-file` | 提示先指定路径文件，在条件满足后才提供 `--pathspec-file-nul` |

PowerShell 根据所用的 5.1 或 7 及平台选择内置参数表。逐键查询只读随程序打包的数据，不导入用户模块或调用动态参数脚本。自定义规格优先。表中没有的第三方模块、特定驱动器提供的动态参数和其他小版本的差异，请以当前会话的帮助为准。[数据来源与验证范围](validation/p7-catalog.md)。

## 并行试用

在已准备好私有编辑器和 ConPTY 构建资源的源码目录运行以下命令。脚本只接受未占用的目标目录，重新安装请给 `-Destination` 指定新位置。

```powershell
cargo build --release --locked --bin blueberry
.\scripts\prepare-development.ps1
& "$env:LOCALAPPDATA\Blueberry-Dev\Blueberry-Dev.cmd"
```

直接调用 `blueberry-dev.exe` 也可以。从目标项目目录启动时保留当前目录。启动器接受 `--shell powershell.exe --psreadline-version 2.0.0` 或 `--shell pwsh.exe --psreadline-version 2.4.5`。没有指定时使用自动选择。

开发版按可执行文件名 `blueberry-dev.exe` 识别并行模式。配置、规格、选择统计和缓存位于同目录的 `config` 与 `cache`。启动器不写入 PATH、Profile、注册表或原有安装。独立开发会话里用临时别名 `blueberry-dev` 调用新功能。已有的 `blueberry` 仍可指向 Beta 3。两者沿用相同的源码包版本号。请用可执行文件路径区分版本。

## 修改一项

输入 `docker run -p 8080:80 --name web nginx`，暂时别按 Enter。按 **Ctrl+Alt+P**，选择 **编辑当前命令**，选中 **主机端口**。输入 `3000`，右侧预览会更新。Enter 将修改填回原行，Ctrl+Z 撤销本次替换。再次按 Enter 才会运行命令。Esc 放弃编辑，Shift+Tab 返回。

![PowerShell 实测的字段列表](assets/command-fields.png)

![只修改主机端口，原来的容器端口和名称仍可见](assets/command-port.png)

- 填写缺失字段时可直接进入下拉菜单。试试 `cargo test --release -p` 或 `git -C "D:\My Project" switch -c`。
- `docker compose -f compose.dev.yml up -d` 优先读取显式配置中的服务。Compose 读取器只识别常见的缩进结构，不展开变量、模板或远程引用。
- 输入管道后，把光标移到要编辑的片段。编辑器保留其他片段的原文。表达式、重定向或语义不明确的片段可能只读或不提供编辑。对未支持的命令仍可手动补全。
- 在空行打开工作台，输入“从 main 开个新分支”，确认分支名称后核对起点。也可试试 `qhfz`、`yunxingceshi`、`pnpm 执行脚本`。检索按已维护的词项、短语、项目标记和本地选择统计排序，项目标记每次打开工作台时刷新。

## 看懂参数

在工作台选 **解释当前命令**，用方向键逐项查看用途、取值、风险和修改建议。F1 可切换详情，PageUp / PageDown 翻页。警告只反映当前规格或本地清单，可能与工具版本或项目的其他工作区不同。所有诊断只做提示。

![PowerShell 中检查 Cargo 缺失包名](assets/command-inspect.png)

```powershell
blueberry-dev inspect --line 'cargo test --release -p' --json
blueberry-dev inspect --line 'docker run -p 80 nginx'
blueberry-dev inspect --line 'npm run build' --cwd .
```

`--cursor` 默认在行尾。光标与字段的 `span.start`、`span.end` 是 UTF-8 字节位置，区间左闭右开。PowerShell 桥接层负责 UTF-16 转换。JSON 包含用户输入的字段原文和取值，分享前请脱敏。

## 从错误找到下一步

保留或重新输入出错的命令，按 **Ctrl+Alt+P**，搜索 `xf`，按 Enter。粘贴已脱敏的一行报错，例如在 `git push` 上使用 `fatal: The current branch topic has no upstream branch.`。工作台会提供 `git branch -vv` 查看跟踪关系，远端和目标分支由你核对。**Tab 只填回，Esc 忽略。** 无法确定时只显示说明。粘贴请使用终端的粘贴功能。默认不会自动读取输出或剪贴板。

![基于手动输入的 Git 错误显示本地建议](assets/command-fix.png)

命令行也可运行 `blueberry-dev fix --line 'git push' --error 'has no upstream branch' --json`。传给 CLI 的参数可能保存在宿主历史中，涉及敏感信息时请先脱敏并使用工作台。

50 条规则覆盖 Git 12、npm 和 pnpm 9、Cargo 8、Docker 和 Compose 7、Python 工具 8、PowerShell 6。规则提供审核过的检查步骤，不把报错里的文字拼进命令。部分建议涉及远程上下文，详情会标出影响。

## 触发与隐私

运行 `blueberry-dev config edit`。Ctrl+4 选择 VS Code 轻量预设，Ctrl+S 保存。它只在 `TERM_PROGRAM=vscode` 时抑制自动菜单。手动补全、工作台和诊断仍可用。宿主如果拦截 Ctrl+Space，可在设置中改为其他快捷键。完整字段见 [配置示例](../config.example.toml)。

```toml
[trigger]
min_chars = 2
characters = "$-/ "
delay_ms = 25
history = false
vscode_light = true

[tools.git.trigger]
option = true
delay_ms = 0

[diagnostics]
project = true

[quick_fix]
observe = false
```

- 触发字符可提前越过最短长度，关闭的分类仍然关闭。延时按最后一次输入计算。手动请求跳过自动触发限制。路径与参数分类依据当前词的语法特征。历史开关控制自动历史建议，显式工作台历史受原隐私设置控制。
- 上条命令观察默认关闭。独立入口使用私有编辑器时可显式开启 `quick_fix.observe`，重启会话后生效。只在会话内存中记录最近一次确认的命令、目录与成功状态。相同目录的失败命令才会出现在入口。嵌套宿主使用手动输入。
- 观察与历史日志独立。隐私模式或 `BLUEBERRY_NO_HISTORY=1` 会禁用观察。以空格开头、疑似含凭据、超长、多行命令会被排除，过滤器不能识别所有秘密。原生 PowerShell 历史和另行启用的日志各自有独立策略。
- 不希望检查项目清单时关闭 `diagnostics.project`。关闭对应工具的动态补全也会禁用该检查。
