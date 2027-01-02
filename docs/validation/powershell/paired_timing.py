"""Windows paired burst diagnostics. Offline audit requires only Python."""

import hashlib
import json
import math
import re
import statistics
import subprocess
import sys
from pathlib import Path

from study_builds import check_hashes

here = Path(__file__).resolve().parent
# Zero-based indices of the 56 shared first choices, frozen before the new
# comparison. A later miss must remain in the denominator.
# fmt: off
indices = (
    0, 2, 3, 6, 7, 11, 12, 13, 20, 21, 22, 23, 24, 26, 28, 29, 30, 31, 35, 36,
    37, 38, 39, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 54, 55, 57, 58,
    59, 60, 61, 62, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 75, 76, 78,
)
# fmt: on
questions = json.loads((here / "questions.json").read_text(encoding="utf8"))
cases = [questions[i] for i in indices]
digest = hashlib.sha256(json.dumps(cases).encode()).hexdigest()
if digest != "c1f60ab6aa0dfd30ab8e929eb598bd9f0d46e4ffe286173bcd416f181c432d52":
    sys.exit("Unexpected timing questions")


def measure(home, relay, cmd, env):
    (home / "cases.json").write_text(json.dumps([cases[0], *cases]), encoding="utf8")
    result = subprocess.run(
        [str(relay), *cmd],
        cwd=home,
        env=env,
        stdout=subprocess.PIPE,
        check=True,
        timeout=280,
    )
    record = json.loads(result.stdout)
    record["questions_sha256"] = digest
    return record


def valid(row):
    correct, first, fill, confirm = row
    return (
        correct is True
        and all(type(v) in (int, float) and math.isfinite(v) for v in row[1:])
        and 0 < first < fill
        and 0 < confirm <= fill - first + 0.00001
    )


def audit(folder):
    if sys.flags.optimize:
        sys.exit("Verification requires assertions. Run without -O.")
    archived = folder.resolve() == here / "timings"
    paths = set(folder.glob("timing-*.json"))
    if not paths:
        sys.exit("No timing observations found")
    relays = set()
    engines = {"next": set(), "psc": set()}
    for shell, editor in [("51", "2.0.0"), ("7", "2.4.5")]:
        if not any(folder.glob(f"timing-{shell}-*.json")):
            if archived:
                sys.exit(f"Missing archived PowerShell {shell} timings")
            continue  # Allow a single editor in a fresh capture directory.
        for tool, hashes in engines.items():
            rows = []
            for order in (1, 2):
                for language in ("zh-CN", "en-US"):
                    path = folder / f"timing-{shell}-{order}-{language}-{tool}.json"
                    paths.remove(path)
                    item = json.loads(path.read_text(encoding="utf8"))
                    assert item["questions_sha256"] == digest
                    assert item["engine"] == tool and item["order"] == order
                    assert item["language"] == language and item["editor"] == editor
                    check_hashes(tool, item["hashes"])
                    hashes.add(json.dumps(item["hashes"], sort_keys=True))
                    if archived:
                        # The two assays use different relays but the same tools.
                        name = path.name.replace("timing-", "conpty-framed-", 1)
                        other = here / "observations" / name
                        observed = json.loads(other.read_text(encoding="utf8"))
                        assert observed["hashes"] == item["hashes"], name
                    assert re.fullmatch("[0-9A-F]{64}", item["relay_sha256"])
                    relays.add(item["relay_sha256"])
                    assert len(hashes) == len(relays) == 1
                    assert len(item["rows"]) == 57
                    if not valid(item["rows"][0]):
                        print(path.name, "warmup unconfirmed")
                    rows.extend(item["rows"][1:])
            passed = sum(map(valid, rows))
            print(shell, tool, f"confirmed {passed}/{len(rows)}")
            if passed != len(rows):
                print("incomplete observations, no latency percentiles")
                continue
            for i, label in enumerate(("first", "fill", "after accept"), 1):
                values = sorted(row[i] for row in rows)
                print(
                    label,
                    "median",
                    round(statistics.median(values), 3),
                    "p95",
                    round(values[math.ceil(len(values) * 0.95) - 1], 3),
                )
    assert not paths, paths


if __name__ == "__main__":
    audit(Path(sys.argv[1]) if len(sys.argv) > 1 else here / "timings")
