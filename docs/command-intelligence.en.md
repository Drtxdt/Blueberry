# Offline command assistance for PowerShell

This candidate is built from the local development branch. The public Beta 3 package predates these features. See the [Chinese guide](command-intelligence.md), [spec SDK](spec-sdk.md) and [validation notes](validation/command-intelligence.md).

## Parameter suggestions and edits

Try these fragments in the Next development build. You can also place the cursor before a pipeline. Accepting a suggestion replaces the word being edited and preserves the rest of the line.

| Input | Expected behavior |
| --- | --- |
| `python -X dev -m http.server --dir` | Complete `--directory` and offer directories for its value |
| `python -m pip show --iso` | Find `--isolated` among the options for pip show |
| `conda run --li` | Show the matching spelling `--live-stream` and suppress duplicate aliases after selection |
| `Sort-Object -Top 5 -Bot` | Hide the conflicting Bottom parameter once Top is set on PowerShell 7 |
| `Get-Item -lp` | PowerShell 7 keeps `-lp`. In 5.1 fuzzy matching offers `-LiteralPath`. Both support `-PSPath` |
| `Get-Item -ea:Si` | Complete `-ea:SilentlyContinue`, preserving the alias and colon |
| `git restore --pathspec-file` | Show the required file argument before offering `--pathspec-file-nul` |

PowerShell suggestions use a bundled parameter table for the platform and edition. Keystrokes never import user modules or run dynamic parameter blocks for these lookups. Local specifications take priority. Consult session help for third-party modules, provider-specific parameters and version differences. See [data sources and scope](validation/p7-catalog.md).

## Run alongside Beta 3

From a source checkout with the build prerequisites installed, use PowerShell.

```powershell
cargo build --release --locked --bin blueberry
.\scripts\prepare-development.ps1
& "$env:LOCALAPPDATA\Blueberry-Dev\Blueberry-Dev.cmd"
```

The installer copies the binary as `blueberry-dev.exe`. Keep that name for isolated configuration and cache directories. The launcher accepts `--shell powershell.exe` or `--shell pwsh.exe`. It leaves your profile, PATH, automatic startup and installed release unchanged. The development session adds a temporary `blueberry-dev` alias. Both builds still report the Beta 3 package version.

## Try four workflows

1. Type `docker run -p 8080:80 --name web nginx` and press **Ctrl+Alt+P**. Choose **编辑当前命令** and select **主机端口**. Type `3000` and confirm the preview. Enter returns the modified command to the editor. Ctrl+Z undoes the replacement. Esc cancels a pending edit. Dynamic expressions may be read-only.
2. Type `cargo test --release -p` and choose **解释当前命令**. Inspect the missing package, fields and examples. F1 toggles detail and PageUp or PageDown scrolls it. Diagnostics are advisory. The CLI also accepts `blueberry-dev inspect --line 'cargo test --release -p' --json`. Cursor and half-open range offsets use UTF-8 bytes.
3. From an empty palette, try `qhfz`, `yunxingceshi` or `从 main 开个新分支`. The last phrase prefills the base branch. Check the value before confirming. Local project markers, spelling variants and selection statistics inform the ranking.
4. With `git push` on the edit line, open the palette, type `xf`, press Enter and paste a sanitized one-line error such as `has no upstream branch`. Tab inserts a suggested check for review. Esc ignores it. The tool never executes a suggested repair. When evidence is ambiguous it offers no automatic replacement.

## Settings and privacy

See [config.example.toml](../config.example.toml). Use `blueberry-dev config edit`, Ctrl+4 and Ctrl+S for the optional VS Code preset. With `TERM_PROGRAM=vscode` this suppresses automatic menus. Manual completion and the palette remain available. The trigger section controls minimum length, early trigger characters, delay and per-category visibility. A section such as `[tools.git.trigger]` overrides selected fields.

Quick Fix uses manually supplied text. It never monitors terminal output or reads your clipboard automatically. The direct editor can optionally remember the most recent accepted command, working directory and success flag in session memory. Enable `quick_fix.observe` explicitly and restart the session. Only failures in the current directory are offered. Private mode disables observation. This setting is independent of the command journal. Native shell history still follows its own policy. Remove credentials before sharing text, CLI arguments or JSON output.
