"""Build the offline migration inventory from the pinned Fig snapshot and registry."""
from collections import Counter
from pathlib import Path
import json
import tomllib

ROOT = Path(__file__).resolve().parents[1]
coverage = json.loads((ROOT / "specs/fig/coverage.json").read_text("utf8"))
tools = tomllib.loads((ROOT / "specs/registry/tools.toml").read_text("utf8"))["tools"]
known = {tool["name"]: tool["providers"] for tool in tools if tool.get("providers")}
supported = {
    "cargo": "工作区包、特性、目标与示例",
    "git": "分支、引用、远端与工作树",
    "npm": "本地脚本和依赖",
    "pnpm": "工作区包与项目脚本",
    "yarn": "工作区和项目脚本",
    "bun": "本地脚本和工作区",
    "ssh": "本机 SSH 配置中的主机别名",
    "rustup": "本地工具链和目标",
    "deno": "本地任务",
    "nr": "项目脚本名，需安装 dev-tools.toml 示例",
    "cd": "本地目录，内置路径补全",
}
planned = [
    ("部分覆盖", "已有路径或同族提供器，需要补入口与参数映射",
     "scp sftp python3 pip pip3 docker-compose sqlite3 ansible-playbook node npx java"),
    ("声明式迁移", "优先读取 package.json 的 scripts、依赖和配置目录",
     "bunx cap capacitor cordova eslint expo expo-cli hexo ignite-cli lerna nativescript ng ni ns nx oxlint pm2 pnpx react-native redwood rollup rush rushx shadcn-ui ts-node tsc tsx turbo vite vsce yalc yo"),
    ("声明式迁移", "可先投影本地 JSON 或 TOML 清单中的表键",
     "composer elm elm-json mamba pipenv pyenv ruff scarb serverless sls streamlit truffle wasm-bindgen"),
    ("声明式迁移", "可先按文件类型和目录提供本地配置或输入文件",
     "ant arduino-cli assimp autocannon bat bazel black browser-sync bundle checkov curl dd degit direnv drush ffmpeg file flutter glow gource hugo iconv julia mask meteor mongoimport pandoc pdfunite php phpunit-watcher pod pre-commit r rails rake rich robot rojo rscript rsync rubocop scc subl swift tfsec tokei trivy typst xc xcodeproj"),
    ("需要原生提供器", "平台状态、进程或设备列表需要独立实现并限定权限",
     "apt asdf brew chown chsh codesign defaultbrowser defaults dscacheutil echo env firefox fisher fnm fvm gem ibus id jenv kill killall launchctl lsof man mdfind mix mkinitcpio mount n networkQuality networksetup open osascript pkgutil rbenv shortcuts softwareupdate sysctl systemctl tccutil tmux trap unset which xcodes z zellij"),
    ("需要原生提供器", "状态依赖专用工具或集群，需审核离线来源和超时",
     "airflow amplify bosh cf chezmoi cloudflared dapr eb firebase fly flyctl gh git-cliff git-flow git-profile github heroku hub k3d k9s kamal kind kubecolor kubectx kubens limactl multipass okteto podman pulumi rancher rclone sam tailscale terragrunt tfenv tmuxinator"),
    ("暂不支持", "涉及密钥、凭据或受限数据，排除自动读取",
     "aws-vault doppler dotenv-vault envchain gpg login op pass passwd wifi-password ykman"),
]


def classify(name):
    if name in supported:
        return "已覆盖", supported[name]
    if name in known:
        return "部分覆盖", "已注册 " + "、".join(known[name][:2]) + "，仍需逐项核对选项"
    for category, reason, ids in planned:
        if name in ids.split():
            return category, reason
    return "暂不支持", "尚无已验证的本地数据映射，保留静态规格"


def report():
    rows = [(name, *classify(name)) for name in sorted(coverage["withDynamicFields"])]
    assert len(rows) == len(set(r[0] for r in rows)) == 274
    counts = Counter(row[1] for row in rows)
    lines = [
        "# Fig 动态命令迁移清单", "",
        f"基于仓库内 Fig {coverage['version']} 的 {len(rows)} 个动态根命令。按每个命令的首个可交付场景分级，未逐个执行上游生成器。“已覆盖”只承诺表中注明的场景。声明式迁移是待办建议，文件候选不会替代工具的运行状态。", "",
        " · ".join(f"{k} {v}" for k, v in counts.items()),"",
        "| 命令 | 状态 | 范围或依据 |","|---|---|---|",
    ]
    lines.extend(f"| {cmd} | {category} | {reason} |" for cmd, category, reason in rows)
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    (ROOT / "docs/fig-dynamic.md").write_text(report(), encoding="utf8", newline="\n")
