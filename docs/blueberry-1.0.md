# Blueberry 1.0 开发版评估

评估基线为本仓库 `7dbdc19`，上游为 [microsoft/inshellisense 的 ca618aa](https://github.com/microsoft/inshellisense/tree/ca618aaee718b1d9e0c2ffe170b576e880df76b7)。本页区分源代码核对、命令行实测和待验收项目。早期测量来自 `1.0.0-alpha.1`，当前预发布版见 [1.0 Beta 3 验证记录](v1.0.0-beta.3-validation.md)。

## 先试中文向导

在开发版的独立 PowerShell 会话里按 Ctrl+Alt+P，输入“新建并切换分支”或 `xjbqhfz`。选中模板，填入 `feature/demo`，起点填 `main`。在表单里可以用 Shift+Tab 返回。确认后应在输入行看到 `git switch -c feature/demo main`，仍需你按 Enter 执行。Esc 取消填写。模板只做参数校验，无法判断一个分支在当前工作区是否适合切换。

开发版把候选分行显示。标题栏的“参数 2/2”表示正在填写第二个字段，底部的“3/8”表示共有八个候选，当前高亮第三个。方向键切换时预览同步更新，PageUp 和 PageDown 翻页。输入片段后按 Tab 补全当前值，按 Enter 确认。手动输入和建议值分开显示，可选字段可以直接跳过，有默认值时会列出默认值。Git 分支、项目脚本等候选取自本地，每个动态字段最多返回 100 项。

`blueberry hub`、`blueberry tools` 和 `blueberry config edit` 复用候选列表的配色、边框与选中标记。在设置中对主题、图标样式或边框按 Enter 展开选项，用 ↑ / ↓ 浏览，Enter 确认或 Esc 返回，Ctrl+S 保存配置。独立的 `blueberry hub` 确认后复制或打印命令。

```powershell
blueberry guide 新建并切换分支 --set branch=feature/demo --set base=main
blueberry guide xjbqhfz --json
blueberry guide 运行项目脚本 --json --choices
blueberry guide npm-run --set script=dev
blueberry guide git-log --shell bash --set "path=src/my file.rs"
```

开发版的 80 个内置向导覆盖 Git 分支、工作树、日志和差异，Cargo 构建与测试，uv 虚拟环境、依赖、脚本与测试，npm、pnpm、Yarn、Bun，Compose，PowerShell 文件搜索、ripgrep、pytest、Ruff、VS Code 和 Codex 分支审查。`--choices` 根据已提供的字段查询下一步的本地候选，例如 `package.json` 中的脚本名。拼音通过显式词表匹配，未接入在线翻译或语言模型。`--shell` 可以为 Bash、Zsh 或 PowerShell 渲染参数引号，模板本身依赖的命令仍需在相应环境中可用。

## 与同类工具的差距

| 参考实现与资料 | 基线和本次补齐的部分 | 仍有差距 |
|---|---|---|
| [inshellisense 使用说明](https://github.com/microsoft/inshellisense/blob/ca618aaee718b1d9e0c2ffe170b576e880df76b7/README.md) 和[规格加载器](https://github.com/microsoft/inshellisense/blob/ca618aaee718b1d9e0c2ffe170b576e880df76b7/src/runtime/specs.ts) | 原先主要面向 Windows PowerShell。新增各 Shell 初始化脚本、Fig 声明数据、包装命令解析、选项关系、离线 TOML 安装和来源查询。 | 上游可加载 JavaScript 规格、运行生成器、按工具版本选择规格。Blueberry 只导入可静态读取的数据，动态值依赖已有 Rust 提供器。脚本适配器没有 Windows 独立会话的逐键菜单。 |
| [VS Code 终端 IntelliSense](https://code.visualstudio.com/docs/terminal/shell-integration) 和[扩展源码](https://github.com/microsoft/vscode/tree/main/extensions/terminal-suggest/src) | 既有 PowerShell 原生提示、路径、项目数据与帮助缓存。补上空结果状态、边界行为、宽屏详情、纠错原因、独立会话选择学习和双菜单风险提示。 | VS Code 还能按提供器、触发字符和输入位置细分策略，拥有编辑器和远端上下文。当前没有 VS Code 扩展接口、远端同步或执行失败后的终端快速修复。 |
| [Warp 自动建议](https://docs.warp.dev/terminal/command-completions/autosuggestions/) 和[命令纠正](https://docs.warp.dev/terminal/entry/command-corrections) | 把收藏和最近命令带入独立菜单，拼写误差标明原因。可选 PSReadLine 行内预测。 | 没有自动应用纠正、跨设备模型或基于错误输出重写整条命令。 |
| [Atuin 历史筛选](https://docs.atuin.sh/main/guide/advanced-usage/) 和 [PSReadLine 预测](https://learn.microsoft.com/en-us/powershell/scripting/learn/shell/using-predictors) | 新增可选的项目、目录、会话、成功状态查询。对敏感命令做启发式过滤。 | 新日志只接入 Windows 独立 direct 宿主。没有同步、加密保险库或远程索引。 |
| [Carapace 桥接](https://carapace-sh.github.io/carapace-bin/spec/bridge.html) 与 [Nushell 外部补全](https://www.nushell.sh/cookbook/external_completers.html) | 提供独立的输入行、候选列表和 JSON 接口，多种 Shell 共享同一 Rust 引擎。 | 只支持本项目定义的适配器。复杂替换、引号、原生脚本叠加和各 Shell 的键位仍需分平台验证。 |
| [IntelliJ IDEA 终端](https://www.jetbrains.com/help/idea/terminal-emulator.html) | 现有目录、项目模板与本地任务识别，加上可选择 Shell 的临时会话。 | IDE 的标签页恢复、工程模型与运行配置集成由 IDE 负责，当前没有这些上下文。 |

## 样本与规格覆盖

用同一套 `complete --line … --json --explain` 样本比较。机器安装的工具、仓库分支和帮助缓存会影响结果。表内只核对相应候选是否出现，避免把候选数和质量混为一谈。

| 输入 | 基线观察 | 此次验证 |
|---|---|---|
| `git log --one`、`git -C . log --one` | 有 | `--oneline` |
| `cargo test --feat`、`Get-ChildItem -Fi`、`git switch ` | 有 | `--features`、`-Filter`、本仓库分支 |
| `node --in`、`npx --pa` | 缺 | `--interactive`、`--package` |
| `curl --hea`、`rg --glo`、`code --inst` | 缺 | `--header`、`--glob`、`--install-extension` |
| `sudo git log --one`、`git status \| rg --glo` | 缺 | `--oneline`、`--glob` |
| `aws s3 `、`gcloud compute ` | 缺 | `cp`、`instances` 等静态子命令 |
| `git log --format=` | 缺 | `--format=oneline` 等格式 |

- 开发版的原生中文规格有 100 个根命令、787 个上下文。扩展数据来自 [Fig autocomplete](https://github.com/withfig/autocomplete) `@withfig/autocomplete@2.675.0`。可导入的 708 个根命令共 49,465 个上下文，包含 11 组手工补充的静态基础规则。两套数据存在重叠和别名，不应直接相加。
- [转换报告](../specs/fig/coverage.json) 标出 274 个含动态字段的命令。这个数字是静态扫描的结果，不代表 274 个命令均缺失，也不代表生成器已全部移植。对比不同工具时应比较具体输入和参数，不能用根命令数判断完整兼容性。
- `specs list --json` 列出原生节点和未被原生名称或别名占用的扩展根。`imported_contexts` 给出扩展索引总数。`complete --explain` 可追踪候选来源，用户自定义规则优先。`aws`、`az`、`gcloud` 在原生默认节点上追加扩展子命令。离线规格不会自行登录或枚举云端账号。
- 维护者可在仓库根运行以下命令重新生成索引源码，普通编译和运行无需 Node.js。导入器校验压缩包 SHA-512，用 Acorn 解析语法树，不导入或执行第三方 JavaScript。请审阅生成差异及来源声明后再分发。

```powershell
npm ci --ignore-scripts --prefix xtask
npm pack @withfig/autocomplete@2.675.0 --ignore-scripts
node --max-old-space-size=3072 xtask/import-fig.mjs withfig-autocomplete-2.675.0.tgz
cargo test --locked -p blueberry-catalog
```

随包 [LICENSE](../specs/fig/LICENSE) 标注 MIT，npm 清单的 license 字段为 ISC。项目保留了包内的许可原文及版权声明，Beta 3 已核对固定归档与包内许可原文，元数据差异留待上游澄清。

## 环境变量补全

在 PowerShell 提示符或参数位置键入 `$`、`$e` 或 `$env:`。例如 `Write-Output $env:ht` 会提示 HTTP 和 HTTPS 代理变量。按 Tab 填入名称。在双引号内只替换变量片段，单引号和反引号转义保留字面含义。带括号的名称会写成 `${env:ProgramFiles(x86)}`。

输入 `$env:HTTP_PROXY=`，再按 Tab 可以填入下面的示例。请先把端口改成实际使用的端口。只有按 Enter 提交后，PowerShell 才会执行赋值。

```powershell
$env:HTTP_PROXY="http://127.0.0.1:7897"; $env:HTTPS_PROXY="http://127.0.0.1:7897"
```

在同一行先写一条代理赋值，再输入分号和 `$`，菜单可以补上另一条。端口只取自当前行引号内的 `http://127.0.0.1:端口`，范围为 1 到 65535。带用户信息、路径或表达式的地址不会被复用。示例没有探测或启动代理服务。

名称来自当前进程、内置开发工具清单和最近的 PSReadLine 记录。未设置的常用变量也可以补全。历史读取沿用原有的后台任务和上限，只从行首 `$env:NAME` 查询或赋值中提取最多 64 个不同的名称，忽略前导空白和常见敏感名称。名称按最近使用顺序保存在内存中。补全不会将历史或环境中的值写入建议。变量名本身也可能暴露项目细节。设置 `history.private = true`、`history.ignore_psreadline = true` 或 `BLUEBERRY_NO_HISTORY=1` 可关闭历史来源，仍可使用当前环境和常用名称。

## 运行、诊断与隐私

- Windows x64 的主入口是 `blueberry run --shell pwsh` 或 `blueberry run --shell powershell`。匹配到受支持的 PSReadLine 时，direct 通过私有模块和命名管道工作。仍可显式选择 `--host-mode nested`。不自动更改用户的系统模块、启动脚本或 VS Code 设置。
- 在支持自动菜单的独立会话中，输入第一个有效字符后显示候选、参数提示、等待或无匹配状态。Esc 隐藏，后续编辑重查。空行和原生历史浏览保留 Shell 行为。默认边界行为为循环。`[completion] boundary` 支持 `wrap`、`wait`、`exit`。宽度足够、可显示至少三项且有说明时显示右栏。窄屏使用行内说明或 F1。
- `blueberry init --shell bash` 仅输出脚本。`blueberry run --shell bash`、`zsh`、`fish` 会在临时会话加载原生补全。脚本可覆盖同名命令的当前会话补全，需要恢复时退出该会话。`init --shell pwsh` 注册 PowerShell 原生参数补全。`nu`、`xonsh`、`cmd` 暂列实验，CMD 仅提供 `bb` 查询宏。
- `complete --shell zsh --line 'env LANG=C sudo git log --one' --json` 中的 `--cursor` 及替换范围以 UTF-8 字节计。适配器可用 `--stdin --words`，一行一个待插入的值。Bash、Zsh、Fish 的按键和渲染由本机行编辑器控制，每次请求会启动 CLI。长管道、子命令替换和特殊引号仍有语义限制。
- `blueberry doctor --json` 报告构建、规格、终端和编辑器能力。检测到 VS Code 环境时提示可能存在两组菜单。只有实际冲突时才需要按个人偏好调整 `terminal.integrated.suggest.enabled`。
- `blueberry config edit` 可设置隐私模式、隔离 PSReadLine 历史、行内预测和项目历史。在新会话生效。默认 `history.record = false`。启用后，独立 direct 宿主在下一次读行时收到上条已接受命令的成功状态。退出前没有下一次提示符的命令不会入库。日志在配置旁的 `history.json` 或显式配置同名的 `*.history.json`，最多 2,000 条且不超过 4 MiB，以较小限制为准。
- 日志含明文命令、目录、项目、时间、随机会话标识及成功标记。前导空白、多行、常见凭据参数会被排除。过滤可能误判或遗漏秘密。处理敏感数据时建议启用 `history.private = true` 或在启动前设置 `BLUEBERRY_NO_HISTORY=1`。这些开关不会清除已有数据。`history.ignore_psreadline = true` 允许仅开启经筛选的本地日志。Shell 自身的记录行为取决于宿主与编辑器。
- `blueberry history --scope project --success` 默认用最近的 `.git` 根，没有 Git 仓库时使用当前目录。可选 `directory`、`all` 或 `session --session <ID>`。`learning clear` 清除的是独立的选中次数统计。日志和统计都不上传。
- `blueberry specs install ./demo.toml` 验证合并后的用户规格，在目标已存在时拒绝覆盖。项目包继续采用已有摘要授权，不会因升级自动授权。

## 迁移和回退

先运行 `blueberry migrate --check`。默认目录会校验已有命令库、项目授权文件格式和用户规格。指定 `--config` 时仅检查该配置及其关联规格。旧配置继续可读，执行 `migrate --apply` 才写入 `schema_version = 2` 并在旁边创建 `.v1.backup.json`。备份包含原文和迁移前后的 SHA-256。`migrate --rollback` 在内容一致时恢复原始字节，包括 BOM、换行与注释。若迁移后又改过配置，程序会拒绝覆盖。

本次沿用已有数据目录，收藏、模板、授权、规格和启动行为无需复制。`blueberry rollback` 仍是托管安装的程序包回退。两种回退独立。没有改动本机实际安装或启动文件。

## 架构与验证边界

工作区分成 `core`、`parser`、`catalog`、`providers`、`ranking`、`session`、`terminal`、`guide`、`history`、`cli` 十个库。根包继续负责编排、Windows 传输、原生规格合并、项目提供器与交互表单。列表刷新按修订号和候选身份验证。direct 只在编辑器确认替换后记录选中次数。扩展索引以字节偏移查找，线程只缓存最近 24 个访问节点。排序时每项计算一次匹配等级和使用分数。异步刷新保留用户明确选择的候选。

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --lib --test blueberry --test cli --test engine --test invocation --test specs --test providers
cargo test --locked --test direct_terminal --test editor_smoke -- --test-threads=1
cargo run --locked --release --example completion_latency
```

[热路径基准](../examples/completion_latency.rs) 预热 12 个固定输入，再循环 1,800 轮。记录解析到排序、解析到生成 ANSI 帧、仅重绘三项分布。排序阶段计到整份静态结果可用。基准不含外部进程、终端写入、PTY 传输、PATH 扫描和真实键盘延迟，无法用它证明启动增量、首项可见延迟、完整菜单、导航或空闲 CPU 已达标。发布验收仍需独立的多版本基线、真实终端和人工输入法测试。历史材料保留在 [复审记录](review-round2.md) 和 [性能计划](performance-next.md)。

## 本机测量与复现

Windows x64，Rust 1.94.1，Release 构建。单进程基准每项包含 21,600 个样本，原生规格初始化耗时 2.13 毫秒。数值单位均为毫秒。

| 工作范围 | P50 | P95 | P99 |
|---|---:|---:|---:|
| 解析与排序 | 0.060 | 0.152 | 0.182 |
| 解析、排序与生成菜单帧 | 0.089 | 0.189 | 0.225 |
| 已有结果重绘 | 0.031 | 0.041 | 0.054 |

另用 `probe --host` 在真实 ConPTY 中启动 16 个 PowerShell 7 无配置会话。每对会话共用一个临时应用目录，先测无缓存，再验证命令索引后测命中。操作系统缓存保持原状。每次启动输入 `ss-ben0`，随后替换末位数字 10 次。下表计时从发送输入到屏幕缓冲区同时出现目标编辑行和对应候选，单位为毫秒。

| 命令索引 | 首次菜单样本数 | 首次 P50 | 首次 P95 | 热编辑样本数 | 热编辑 P50 | 热编辑 P95 |
|---|---:|---:|---:|---:|---:|---:|
| 未命中 | 8 | 23.31 | 32.97 | 80 | 2.31 | 7.73 |
| 命中 | 8 | 23.74 | 25.46 | 80 | 2.29 | 7.45 |

原始 PATH 存在不可读的目录或条目，跟踪记录出现 `index_exhausted_with_errors`，因此无法建立完整缓存。这里保留 PowerShell 7 和 Windows 系统目录，加上测量工具创建的模拟命令目录。这个范围便于复现，无法代表任意开发环境。仅复现本表时，可在已经构建程序的 PowerShell 中运行以下命令。PATH 在结束时恢复。

```powershell
$pwsh = (Get-Command pwsh.exe -CommandType Application | Select-Object -First 1).Source
$previous = $env:PATH
try {
    $env:PATH = "$(Split-Path -Parent $pwsh);$env:SystemRoot\System32;$env:SystemRoot"
    .\target\release\blueberry.exe probe --host --iterations 8 --shell $pwsh
} finally {
    $env:PATH = $previous
}
```

取消不需要的项目和路径查询之前，同一类探针各测 3 次启动、30 次热编辑，热编辑 P95 为 10.58 和 11.28 毫秒。优化后静态查询直接得到已完成的空来源结果，减少线程唤醒和重复菜单帧。两轮样本数和机器负载都有差异，不能据此推算普遍提速比例。

受控环境中的热编辑 P95 已低于 8 毫秒。首次菜单仍超过 20 毫秒。到首个提示符的进程总耗时中位数约 1.4 秒，包含 PowerShell 自身启动，尚未计算相对纯 Shell 的启动增量。以上测试没有区分首项与全部异步候选可见的时间。正式验收还需三种编辑器组合的配对启动、首项、完整菜单、导航、空闲单核占用，以及 Windows Terminal 和 VS Code 中的中文输入法与缩放实测。

## 验证记录与已知问题

- Windows x64 和 Linux x86_64 musl 均完成编译及工作区 Clippy 检查，警告按错误处理。Rust 格式、已发布版本文档一致性和 Git 差异检查通过。Windows 本地临时核心包的必要文件、旧版安装器使用的登记表路径及 SHA-256 通过核对。没有签名、发布或修改现有安装。
- Windows 选定的 31 组 Rust 测试合并运行，356 项通过，1 项失败，14 项标记忽略。受测范围含解析、规格、排序、提供器、历史、迁移、命令向导和原生终端交互。PowerShell 7 搭配 PSReadLine 2.4.5、Windows PowerShell 5.1 搭配 2.0.0 与 2.4.5，均通过私有编辑器补全、Tab 填入和取消检查。Python 测试 116 项通过，2 项跳过。
- 合并运行失败的是 `direct_ctrl_c_during_native_process_preserves_session_and_prompt`。从父 PowerShell 启动时，子 PowerShell 7.7.0 在第一次中断外部程序时退出。屏幕记录包含 `System.ObjectDisposedException`、`CancellationTokenSource.Cancel()`、`PipelineProcessor.Stop()` 和 `ConsoleHost.HandleBreak()`。相同测试二进制单独连跑五次均通过，尚未确定根因。早期工具页取消慢查询的用例也曾两次超时，后续连续三轮及最后合并运行均通过。
- WSL Ubuntu 22.04 中使用 Linux 原生二进制验证 Bash 和 Zsh 交互会话注册，另用 Bash、Zsh、Fish 3.3.1 回调查询 `git log --one`，均得到 `--oneline`。Windows PowerShell 7 的 `TabExpansion2` 也返回该值。未在 macOS、Nushell、Xonsh、CMD 上做实际交互验收。
- 临时 SDK、依赖缓存、二进制和验证包已从工作树清除。原构建目录中发现的独有源文件、Windows Terminal 未提交修改和补丁在本机 `experiments/recovered-local/` 中独立保留，269 个文件与 SHA-256 清单一致。目录已忽略，不会自动进入提交。既有版本的归档材料保留在 `docs/benchmarks/`。
