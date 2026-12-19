# Zsh 逐键与手动补全对照

以下是已知任务的开发记录。它只能说明这两个构建在指定环境和题目上的表现。独立题集仍封存。默认配置、日常配置、更多工具和正式包验收另做。

## 同机对照

- WSL 中的 Ubuntu 24.04 断网容器，Zsh 5.9、Git 2.43、GNU grep 3.11。每组有单独的临时 HOME。首次初始化发生在计时前。
- [PSCompletions 8.0.6](https://www.powershellgallery.com/packages/PSCompletions/8.0.6) 使用发布包的 Linux x64 程序和 Zsh 适配器。按[第五阶段](p5-ecosystem.md)准备 Git 和 GNU grep 包及命令映射。分别用 Tab 和 F6 触发，选中目标并确认在备用屏幕后用 Enter 接受。
- [rfig 0.3.1](https://github.com/tamia6/rfig/releases/tag/v0.3.1) 使用发布包及其 Zsh 集成，完成初始化并启用原生补全。自动显示后用右箭头接受。所用压缩包 SHA-256 为 `4ad70be557f530cd140a897d3aaf6093fa3424459ae30651feeeeef3c2781838`。
- Blueberry 自动菜单和 F6 菜单均用 Tab 接受。全部工具以同一段输入开始。解析 PTY 可见区域，按需向下导航，只在确认目标选中后接受。用 F10 只读探针检查真实 ZLE 缓冲区。没有执行被测命令。
- [公开任务](../../tests/fixtures/zsh-shared-timing.json)每组 20 条，每种界面语言两轮，第二轮反转工具顺序。语言设置不保证每款工具均有翻译。定时脚本核验题集、可执行文件、适配器和包映射。每个工具的每种模式共 80 次，计时 76 次。
- `git diff-` 在预检时已知 Blueberry 缺少子命令，两次报告都计入准确率，均不计时。计时的 19 条出现失败时保留缺失项，复算时按无穷大排序。每组只有 19 个计时输入，最近秩 P95 即该组最大值，不能外推到真实用户分布。

## 两次结果

[首测原始行](p7-known-zsh.json)来自 `058d1b38`。两种 Blueberry 入口的前三命中和正确回填均为每组 19/20，缺失的是 `git diff-`。三组对照均为 20/20。加入 Git 的 diff-files、diff-index 和 diff-tree 后，[复测原始行](p7-known-zsh-followup.json)来自 `4a9ad56f`。全部五种模式每组两个指标均为 20/20，准确率持平。修复直接使用过本题。

复测每列为毫秒。手动的输入到可见包括等到输入回显再发唤起键的时间。自动菜单从写入末次输入计时。回填时间包含导航、测试程序判断和读取实际缓冲区，不能当作程序内部处理耗时。差值为 Blueberry 减去对应模式的对照值，自动对照 rfig，F6 对照同键的 PSCompletions。

| 语言 | 轮 | 入口 | 输入到可见 P95 | 触发到可见 P95 | 触发到回填 P95 | 可见差值 | 回填差值 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| zh-CN | 1 | auto | 3.522 | 3.522 | 8.795 | -80.709 | -140.421 |
| zh-CN | 1 | rfig | 84.231 | 84.231 | 149.216 | — | — |
| zh-CN | 1 | manual | 6.355 | 5.861 | 11.917 | -58.376 | -74.997 |
| zh-CN | 1 | psc-tab | 66.520 | 66.107 | 88.968 | — | — |
| zh-CN | 1 | psc-f6 | 64.530 | 64.236 | 86.913 | — | — |
| zh-CN | 2 | psc-f6 | 79.059 | 78.538 | 98.447 | — | — |
| zh-CN | 2 | psc-tab | 69.343 | 69.178 | 93.417 | — | — |
| zh-CN | 2 | manual | 3.919 | 3.380 | 5.934 | -75.158 | -92.512 |
| zh-CN | 2 | rfig | 84.581 | 84.581 | 152.575 | — | — |
| zh-CN | 2 | auto | 3.601 | 3.601 | 13.003 | -80.980 | -139.572 |
| en-US | 1 | auto | 4.260 | 4.260 | 9.609 | -82.629 | -149.896 |
| en-US | 1 | rfig | 86.889 | 86.889 | 159.505 | — | — |
| en-US | 1 | manual | 5.299 | 5.135 | 7.358 | -72.064 | -92.020 |
| en-US | 1 | psc-tab | 70.356 | 69.992 | 95.385 | — | — |
| en-US | 1 | psc-f6 | 77.786 | 77.199 | 99.378 | — | — |
| en-US | 2 | psc-f6 | 70.217 | 70.010 | 93.662 | — | — |
| en-US | 2 | psc-tab | 70.597 | 70.366 | 96.593 | — | — |
| en-US | 2 | manual | 6.658 | 5.984 | 13.120 | -64.026 | -80.542 |
| en-US | 2 | rfig | 93.166 | 93.166 | 162.929 | — | — |
| en-US | 2 | auto | 5.637 | 5.637 | 24.138 | -87.529 | -138.791 |

## 如何复算

在仓库根目录运行。两份 JSON 保存纳秒级观测值、候选排名、编辑行和标识。审计程序在每组同时计算 P50、P95 和缺失数。

```bash
python3 -B docs/validation/audit-typing.py
python3 -B docs/validation/audit-typing.py docs/validation/p7-known-zsh-followup.json
```

重新采集需要在隔离环境里将 rfig 所在目录放在 PATH 首位，提供 pyte 和上述已核对的三个程序。使用新的结果文件。

```bash
python3 -B scripts/compare-typing.py "$exe" "$psc_dir" "$rfig_dir" \
  tests/fixtures/zsh-shared-timing.json "$new_report" --setup legacy
python3 -B docs/validation/audit-typing.py "$new_report"
```

## 补充对照，启用 Zsh 原生补全

用相同的 `4a9ad56f` 程序和公开任务，在所有入口启用 `compinit -D`，Blueberry 在临时 `.zshrc` 中先完成初始化。空目录安装组 [fresh](p7-native-fresh.json) 让原版适配器在断网条件下自行生成默认数据，核查前后仅有内置 psc 包，Git 和 grep 可用 Zsh 的原生补全。另一组 [configured](p7-native-configured.json) 已安装 Git 和 GNU grep 包并配置正确的命令映射。两组均在计时前完成工具初始化，设置本轮语言。PSCompletions 的 Tab 为默认键，F6 为同键比较临时增加的绑定。每次试验用只读探针回查。若有不显示菜单就完成的正确插入，计入回填，不计排名，也不推定可见时间。

每行有中英文各两轮，前三命中和正确回填分别以 80 次为分母。表内时间列给出四个 19 题组的 P95 最小值至最大值，单位为毫秒。每种语言在各自的两轮中交换工具顺序。各组的分位数可以从原始行复算。两组的前三和回填均持平。两轮中 Blueberry 的自动和 F6 入口在相应可见及回填计时上均较短。F6 入口有超过 8 ms 的记录。这里的同题计时与[完整的性能门槛](p7-performance.md)使用不同的场景和统计单位。

| 安装 | 入口 | 前三 | 回填 | 输入到可见 | 触发到可见 | 触发到回填 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| fresh | auto | 80 | 80 | 3.626–6.076 | 3.626–6.076 | 11.087–20.164 |
| fresh | rfig | 80 | 80 | 85.751–98.374 | 85.751–98.374 | 153.254–168.861 |
| fresh | manual | 80 | 80 | 8.878–11.069 | 8.120–8.704 | 15.524–19.053 |
| fresh | psc-tab | 80 | 80 | 51.836–61.153 | 51.588–60.444 | 72.202–86.470 |
| fresh | psc-f6 | 80 | 80 | 46.992–64.644 | 46.268–63.974 | 64.321–85.315 |
| configured | auto | 80 | 80 | 3.967–4.123 | 3.967–4.123 | 9.930–16.620 |
| configured | rfig | 80 | 80 | 82.047–98.629 | 82.047–98.629 | 157.485–179.971 |
| configured | manual | 80 | 80 | 8.735–9.249 | 8.004–8.523 | 14.484–17.973 |
| configured | psc-tab | 80 | 80 | 82.052–87.544 | 81.366–87.185 | 101.774–108.422 |
| configured | psc-f6 | 80 | 80 | 82.145–87.771 | 81.540–87.163 | 102.194–106.708 |

```bash
for profile in fresh configured; do
  python3 -B docs/validation/audit-typing.py "docs/validation/p7-native-$profile.json"
  python3 -B scripts/compare-typing.py "$exe" "$psc_dir" "$rfig_dir" \
    tests/fixtures/zsh-shared-timing.json "$out/$profile.json" --setup "$profile"
done
```

## 方法修订

一次早期试验因 pyte 0.8 读取宽字符的空续格中断，未形成完整报告。另一次只接受空格形式的 GNU grep 选项，把 rfig 的等号形式算成错误。GNU grep 3.11 接受 `--after-context=1` 和 `--after-context 1`。修订后重新固定题目和允许的词形并重跑所有组。只对照选项词形，忽略末尾空格。即使选项名正确，等号后有空格时仍可能需要编辑才能续填数值，本组不证明参数值可直接接续。原试跑日志仅留本机。
