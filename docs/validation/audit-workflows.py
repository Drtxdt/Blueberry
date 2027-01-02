"""Check the P5 known-task PTY comparison. Linux, no network or installed peers."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import sys

if sys.flags.optimize:
    sys.exit("Run without -O to enable integrity checks.")

HERE = Path(__file__).resolve().parent
TEST = runpy.run_path(str(HERE.parents[1]/"scripts/compare-bash.py"))
TASKS = TEST["WORKFLOWS"]
PEERS = ("Blueberry", "PSCompletions")
ORDER = [(lang, n, tool) for lang in ("zh-CN", "en-US")
         for n, tools in ((1, PEERS), (2, PEERS[::-1])) for tool in tools]
SHELLS = ("bash", "zsh", "fish")
BUILDS = {
    "9f9005eff31da13b2dad46e97f758257f445ebb0":
        "660a0a67f401b53cd7fa99bee20951df87c29930c3b86c357a2819fde222e472",
    "7697da3e28cc530cd5dedc34a5610f95ba101078":
        "57fb3fc9961d778b380793cac4021040a8d12d580e6b1b56a5620b00a9aebdd0",
}
INDEX = "0a99576e638c13f9f32c7c5039b452815d04e132e25e3fa46a936ab185c00f41"


def identity(session):
    return session["language"], session["round"], session["tool"]


def target(pair):
    return pair[0].rsplit(" ", 1)[0]+" "+pair[1]


def compact(prefixes):
    report = {"tasks": TASKS, "mapping": TEST["WORKFLOW_PACKAGES"],
              "peer": "PSCompletions 8.0.6", "peer_hash": TEST["HASH"],
              "index": INDEX, "observations": []}
    for (commit, build), prefix in zip(BUILDS.items(), prefixes, strict=True):
        for shell in SHELLS:
            raw = Path(f"{prefix}-{shell}.json").read_bytes()
            run = json.loads(raw)
            assert run["shell"] == shell and run["suite"] == "workflows"
            assert run["build"] == build and run["peer"] == report["peer"]
            assert run["peer_hash"] == TEST["HASH"] and run["peer_bridge"] == TEST["BRIDGES"][shell]
            assert run["catalog_sha256"] == INDEX and run["command_packages"] == report["mapping"]
            packages = {k: run["packages"][k] for k in sorted(set(report["mapping"].values()))}
            assert report.setdefault("packages", packages) == packages
            assert list(map(identity, run["sessions"])) == ORDER
            entry = dict(commit=commit, build=build, shell=shell, shell_sha256=run["shell_sha256"],
                         bridge=run["peer_bridge"], raw_sha256=hashlib.sha256(raw).hexdigest(), sessions=[])
            for session in run["sessions"]:
                rows = session.pop("rows")
                for task, item in zip(TASKS, rows, strict=True):
                    assert (item["line"], item["target"]) == (task[0], target(task))
                    assert item["top3"] == (item["rank"] is not None and item["rank"] <= 3)
                    assert item["correct"] == (item.get("buffer", "").rstrip(" ") == item["target"])
                    assert "visible" not in item
                session["ranks"] = [r["rank"] for r in rows]
                session["buffers"] = [r.get("buffer") for r in rows]
                session["direct"] = [i for i, r in enumerate(rows) if r["direct"]]
                entry["sessions"].append(session)
            report["observations"].append(entry)
    return report


def check(report):
    assert len(TASKS) == 28 and len(set(TASKS)) == 28
    assert [tuple(t) for t in report["tasks"]] == TASKS
    assert report["mapping"] == TEST["WORKFLOW_PACKAGES"]
    assert report["peer_hash"] == TEST["HASH"] and report["index"] == INDEX
    assert set(report["packages"]) == set(report["mapping"].values())
    expected = [(c, s) for c in BUILDS for s in SHELLS]
    shell_hashes = {}
    for (commit, shell), run in zip(expected, report["observations"], strict=True):
        assert (run["commit"], run["shell"]) == (commit, shell)
        assert run["build"] == BUILDS[commit] and run["bridge"] == TEST["BRIDGES"][shell]
        assert shell_hashes.setdefault(shell, run["shell_sha256"]) == run["shell_sha256"]
        assert list(map(identity, run["sessions"])) == ORDER
        totals = {tool: [0, 0] for tool in PEERS}
        for session in run["sessions"]:
            scores = totals[session["tool"]]
            direct = session["direct"]
            assert all(type(i) is int and 0 <= i < len(TASKS) for i in direct)
            rows = zip(TASKS, session["ranks"], session["buffers"], strict=True)
            for i, (task, rank, picked) in enumerate(rows):
                assert target(task) != task[0]
                assert rank is None or (type(rank) is int and rank >= 1)
                if picked is not None:
                    assert picked.rstrip(" ") == target(task) and (rank or i in direct)
                scores[0] += rank is not None and rank <= 3
                scores[1] += picked is not None
        print(commit[:7], shell, "top3, correct out of", 4*len(TASKS), totals)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--collect", nargs=2, metavar=("BEFORE_PREFIX", "AFTER_PREFIX"))
    p.add_argument("--report", type=Path, default=HERE/"p5-workflows.json")
    args = p.parse_args()
    if args.collect:
        result = compact(args.collect)
        check(result)
        with args.report.open("x", encoding="utf8") as out:
            json.dump(result, out, ensure_ascii=False, indent=2)
            out.write("\n")
    else:
        check(json.loads(args.report.read_text(encoding="utf8")))
