"""Check published status independently from the development Cargo version."""
import json
from pathlib import Path
import re
import tomllib

ROOT = Path(__file__).resolve().parents[1]
def check():
    receipts = list((ROOT / "docs/benchmarks").rglob("*-publication-receipt.json"))
    published = []
    previews = {}
    for path in receipts:
        record = json.loads(path.read_text(encoding="utf-8-sig"))
        preview = re.fullmatch(
            r"https://github\.com/Drtxdt/Blueberry/releases/tag/v(\d+\.\d+\.\d+-[\w.-]+)",
            record.get("release_url", ""),
        )
        if preview and record.get("published_at") and record.get("prerelease") is True:
            previews[preview[1]] = (record["release_url"], record["published_at"][:10])
        match = re.search(r"/tag/v(\d+\.\d+\.\d+)$", record.get("release_url", ""))
        if match and record.get("published_at"):
            published.append((tuple(map(int, match[1].split("."))), match[1], record["published_at"][:10]))
    if not published:
        raise ValueError("No published release receipt")
    _, version, date = max(published)
    readme = (ROOT / "README.md").read_text(encoding="utf-8-sig")
    if f"当前稳定版为 [v{version}]" not in readme or f"已于 {date} 发布" not in readme:
        raise ValueError("README stable version differs from publication receipt")
    changelog = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8-sig")
    section = changelog.split(f"## {version}\n", 1)[1].split("\n## ", 1)[0]
    if "尚未公开" in section or f"已于 {date} 公开" not in section:
        raise ValueError("CHANGELOG published status is stale")
    candidate = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    locked = [p["version"] for p in tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"] if p["name"] == "blueberry"]
    if locked != [candidate] or f"## {candidate}\n" not in changelog:
        raise ValueError("Candidate package, lockfile and packaged CHANGELOG section must match")
    if candidate != version:
        notes = changelog.split(f"## {candidate}\n", 1)[1].split("\n## ", 1)[0]
        if candidate in previews:
            url, published_date = previews[candidate]
            if url not in readme or f"已于 {published_date} 公开预发布" not in notes or "尚未公开" in notes:
                raise ValueError("Preview documentation differs from publication receipt")
        elif "尚未公开发布" not in notes:
            raise ValueError("The candidate release notes must identify its unpublished status")
    print(f"Published documentation consistent (stable {version}, candidate {candidate})")
if __name__ == "__main__":
    check()
