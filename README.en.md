# 🫐 Blueberry

[简体中文](README.md) · [Download the Windows beta](https://github.com/Drtxdt/Blueberry/releases/tag/v1.0.0-beta.3) · [Build Next](#build-next) · [Reproduce the comparisons](docs/validation/next.md)

**Blueberry is an offline command assistant written in Rust.** Type part of a command, look up a flag, or edit a single argument without retyping the rest of the line. A menu selection updates the buffer. You decide when to run it.

In **Next**, type `docker run -p 8080:80 --name web nginx`. Open the workbench, choose **Edit command → Host port**, enter `3000` and check the preview. Only `8080` changes. The container port, name and image stay in place. You can try this without a Docker daemon.

![WSL Bash session showing Git completion, a preview of the next options, and the Docker host port editor](docs/assets/blueberry-next-en.gif)

<sub>Recorded in a private Bash session under tmux on WSL. The animation renders captured terminal text and colors with key captions and adjusted pauses. The prompt and examples are synthetic. Neither example command was executed.</sub>

## Choose a version

| Version | How to try it |
| --- | --- |
| [Windows x64 beta.3](https://github.com/Drtxdt/Blueberry/releases/tag/v1.0.0-beta.3) | Download the unsigned prerelease and its SHA-256 file. Verify the archive, extract it and run `.\blueberry.exe run --shell pwsh.exe` or use `powershell.exe` for Windows PowerShell 5.1. [Known limitations](docs/v1.0.0-beta.3-validation.md) |
| **Next** on this branch | Build the multilingual workbench, dropdown forms and enhanced Unix menus from source. The launchers below use their own config and cache. |
| [Stable releases](https://github.com/Drtxdt/Blueberry/releases/latest) | Use a published build if you prefer the regular upgrade path. |

## Build Next

Use Rust 1.94 or newer. Run these commands from this checkout. Both preparation scripts expect an unused destination. If Next is already installed, use the existing launcher or choose a new directory for a separate build.

### Windows x64

Start in PowerShell 7 with Git, Python 3 and curl available. The bootstrap step downloads pinned build dependencies under `target`, including a private .NET SDK, PSReadLine and ConPTY.

```powershell
pwsh -NoProfile -File ./scripts/bootstrap-windows.ps1
cargo build --locked --release --bin blueberry
.\scripts\prepare-development.ps1 -Channel Next
& "$env:LOCALAPPDATA\Blueberry-Next\Blueberry-Next.cmd" --shell pwsh.exe
```

For Windows PowerShell 5.1, pass `--shell powershell.exe`. The supported private editor combinations are PSReadLine 2.0.0 and 2.4.5 on 5.1, and 2.4.5 on PowerShell 7. The standalone launcher leaves your PowerShell profiles, user modules, PATH and default shell in place. Type `exit` to return.

If PowerShell exits while interrupting a native program, inspect the prior session with `& "$env:LOCALAPPDATA\Blueberry-Next\blueberry-next.exe" doctor --json`. A Windows exit code of `0xE0434352` may indicate an unhandled .NET exception. Check the operation’s outcome before starting a new session. Next preserves the exit code and never replays your input. [Diagnostic notes](docs/blueberry-next.md#如果中断外部程序后-powershell-退出)

### WSL and native Linux x86_64

Build inside the target distribution. Install the shells you intend to use.

```bash
cargo build --locked --release --bin blueberry
bash scripts/prepare-next.sh
~/.local/opt/blueberry-next/launch-bash
# Use launch-zsh or launch-fish for the other shells.
```

For one session without installing a launcher, run `./target/release/blueberry run --shell zsh --integration enhanced`. Replace `zsh` with `bash` or `fish` as needed. Pass `--no-profile` to isolate plugin and key conflicts. Use `--integration native` for the shell's usual integration. A session owns its Rust worker and closes it on exit.

See the [Linux x86_64 package guide](docs/linux-package.md) for installation and rollback. In a shell with the relevant tools available, try `py`, `cond`, `ros`, `cd ./` and `grep --ig`. Verify that suggestions follow a change of directory or Conda environment.

With default bindings on Fish 4.1 or later, Next shows the automatic menu on its own if you have no custom insertion binding or explicit autosuggestion setting. To see inline suggestions as well, run `set -g fish_autosuggestion_enabled 1` inside the Next shell or add it to your Fish config. Next leaves your config, vi mode and manual mode alone.

## Use the menu

Next inherits the terminal’s text colors on Unix by default and shows matching characters in bold. Windows defaults to the dark palette. Set `theme` under `[ui]` to `"terminal"`, `"dark"`, `"light"` or `"high_contrast"`. Explicit color overrides still take precedence.

The [Next workflow report](docs/validation/p5-ecosystem.md) covers Python modules, Conda and GNU tools. It includes package aliases, the known inputs, missed completions and open performance issues.

In a shell with a ROS 2 workspace already sourced, open the workbench and type `yxjd` to find **Run a ROS 2 node**. Press Tab to open the form, then pick a package and an executable. Enter confirms the current field. Shift+Tab goes back. Esc cancels. The completed command stays in the input buffer. [Live discovery](docs/validation/p4-ros2.md) is off by default.

| Action | PowerShell on Windows | Bash, Zsh, Fish and Linux pwsh |
| --- | --- | --- |
| Browse suggestions | Type or press Ctrl+Space | Type for suggestions, press F6 for the full menu |
| Edit, explain or fix a command | Ctrl+Alt+P | F7 |
| Filter candidates | Ctrl+F in the menu | Type in the F6 search field |
| Select, insert or cancel | ↑ / ↓, Tab, Esc | ↑ / ↓, Tab, Esc. Click to select, double-click to insert |
| Details | F1 | F1 |
| Mark compatible choices | Ctrl+T | Ctrl+T |
| Continue or go back | Tab inserts the current item. Shift+Tab leaves the filter | → previews the next level. Shift+Tab returns |

On the regular PowerShell line, Enter keeps its PSReadLine behavior and can run the command. Inside an explicit workbench or form, follow the displayed action. The native console keeps mouse text selection. In the PowerShell filter, move through the search text with ← or → and clear it with Ctrl+U. On Linux, Bash and Fish keep native Tab when the menu is closed. Zsh yields to conflicting key bindings. The Linux pwsh 7.6 preview needs a build with the private editor. Enter can still submit a command in Bash, Fish and pwsh. If the terminal intercepts F6 or F7, choose distinct keys from F5 through F12 in the `[unix]` table.

Try `git sw` in a repository, `npm run ` inside a Node project, or `cargo test --release -p` in the workbench to find a missing argument. Search for `新建并切换分支` or its pinyin initials `xjbqhfz` even with an English UI. To get local repair suggestions, search for `xf` and paste a redacted error. The menu shows the proposed replacement before insertion. Expressions with uncertain boundaries stay read-only.

## Language, history and packages

Edit the launcher's `config/config.toml`, merging keys into the existing tables. Start a new session to pick up changes. [Full sample](config.example.toml)

```toml
[ui]
language = "en-US"

[tools.git]
language = "zh-CN"

[history]
native = false
record = false
```

- `auto` follows the locale. Missing translations fall back to the original text. Paths, arbitrary values, local help and user-defined descriptions may be in another language.
- Native history ranking is opt-in. Set `history.private = true` or `BLUEBERRY_NO_HISTORY=1` to turn off Blueberry history use. Your shell manages its own history. Environment suggestions complete names, including `$env:HTTP_PROXY` in PowerShell and `${HOME}` on Unix. Names themselves can be sensitive.
- The built-in catalog covers 238 roots, 1,717 command contexts and 160 guided tasks across shells. Some guides are specific to PowerShell. The separate [Fig import](specs/fig/coverage.json) overlaps with the catalog. Counts must not be added together.
- Use the same Next binary for `specs search git`, `specs info git` and `specs add git`. The offline set includes Git, Cargo, uv and dev-tools. Install local declarations or explicitly supply an HTTPS source and hash. `specs rollback git` requires a prior version. Repository workflows are managed by `packs`. [Specification SDK](docs/spec-sdk.md)

## Results and trade-offs

The [latest Zsh comparison](docs/validation/p7-comparison.md) covers 20 known Git and GNU grep inputs. All modes of Blueberry, PSCompletions and rfig reached perfect top-three and insertion scores. On the 19 timed tasks, Blueberry had lower P95 times to visibility and correct insertion in both rounds, comparing automatic menus with rfig and manual menus with PSCompletions. These inputs informed development. The results apply only to the tested builds and setup. [Performance limits and remaining failures](docs/validation/p7-performance.md)

In the [archived PowerShell study](docs/validation/powershell/README.md), Next (`18f1fab`) and PSCompletions 8.0.6 each attempted 79 inputs twice per language per shell. The [Unix study](docs/validation/bash-paired.md) used 39 shared inputs per shell. These tests count the selected text in an actual editor buffer. Only initially visible choices were considered.

| Archived test | Blueberry Next | PSCompletions 8.0.6 |
| --- | ---: | ---: |
| Correct insertions on Windows PowerShell 5.1 | 316 / 316 | 312 / 316 |
| Correct insertions on PowerShell 7 | 316 / 316 | 312 / 316 |
| Top-three hits per PowerShell version | 316 / 316 | 308 / 316 |
| Correct insertions per Bash, Zsh or Fish run set | 156 / 156 | 156 / 156 |
| Top-three hits per Unix shell | 156 / 156 | 152 / 156 |
| 36 additional inputs before fixes, per Bash or Zsh run set | 112 / 144 | 140 / 144 |

Successful insertions on PowerShell averaged 1.08 keystrokes with automatic suggestions in Next and 2.33 with Tab-triggered suggestions in PSCompletions. These counts exclude the shared prefix and test controls.

All four top-three differences in the shared Unix set came from `npm ins`. PSCompletions led on the new inputs. After targeted fixes, Next reached 144 / 144 on those now-familiar cases. The two tools also differ in extension design. Next uses declarative packages and built-in providers. PSCompletions supports scriptable packages. These samples cannot establish a general ranking. [Builds, timings and limitations](docs/validation/next.md)

Run `python3 -B docs/validation/audit-unix.py` on Linux to verify the archived Unix observations. On Windows, run `python -B docs/validation/powershell/audit.py` and `python -B docs/validation/powershell/paired_timing.py`. Desktop IME placement, focus and host shortcuts still need human verification in Windows Terminal and VS Code. macOS remains a preview.

## Community

[LINUX DO](https://linux.do/)

## License

[MIT](LICENSE) · [Third-party notices](THIRD-PARTY-NOTICES.txt)
