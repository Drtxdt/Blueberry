"""Compare the two upstream runs from one fresh Windows CI job, offline."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import xml.etree.ElementTree as ET


def require(ok, message):
    if not ok:
        raise ValueError(message)


def runs(path, dll):
    by_layout = {}
    for result in (path / "TestResults").glob("*/upstream.trx"):
        summary = json.loads(result.with_name("summary.json").read_bytes())
        layout = summary["layout"]
        require(layout not in by_layout, f"{path.name}: duplicate run for {layout}")
        module, runtime = summary["module"][dll], summary["runtime"]["sha256"]
        require(all(re.fullmatch("[0-9a-f]{64}", digest) for digest in (module, runtime)),
                f"{path.name}: missing binary identity")
        # Data-driven tests may reuse a name. Preserve multiplicity and ignore
        # the runner's nondeterministic result ordering and execution IDs.
        rows = ET.parse(result).findall("{*}Results/{*}UnitTestResult")
        cases = Counter((row.attrib["testName"], row.attrib["outcome"]) for row in rows)
        skipped = Counter(row.attrib["testName"] for row in rows if row.attrib["outcome"] == "NotExecuted")
        passed = sum(row.attrib["outcome"] == "Passed" for row in rows)
        require(summary["coverage_eligible"] is True and summary["failed"] == 0
                and passed == summary["passed"] == summary["executed"] and passed >= 100
                and skipped == Counter(summary["skipped"])
                and passed + sum(skipped.values()) == len(rows) == summary["total"],
                f"{path.name}/{layout}: incomplete upstream results")
        by_layout[layout] = module, runtime, cases
    require(set(by_layout) == {"en-US", "fr-FR"}, f"{path.name}: expected both keyboard layouts")
    require(by_layout["en-US"][:2] == by_layout["fr-FR"][:2], f"{path.name}: binaries changed across layouts")
    return by_layout


def compare(root, version):
    dll = "Microsoft.PowerShell.PSReadLine" + ("2" if version == "2.0.0" else "") + ".dll"
    private = runs(root / version, dll)
    original = runs(root / (version + "-original"), dll)
    for layout, (editor, runtime, cases) in private.items():
        other, host, control = original[layout]
        label = f"{version}/{layout}"
        require(editor != other and runtime == host, f"{label}: expected different editors on the same runtime")
        require(cases == control,
                f"{label}: {sum((control - cases).values())} missing and "
                f"{sum((cases - control).values())} unexpected test outcomes. See both TRX reports.")
        print(label, sum(cases.values()), "matching upstream test outcomes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", choices=["2.0.0", "2.4.5"])
    parser.add_argument("--root", type=Path, default=Path("target/private-editor/upstream-tests"))
    args = parser.parse_args()
    compare(args.root, args.version)
