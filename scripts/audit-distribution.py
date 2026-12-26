"""Cross-check original archives against vendored notices and the prepared editors."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import tarfile
import xml.etree.ElementTree as ET
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]


def check(data, expected):
    actual = hashlib.sha256(data).hexdigest()
    if actual != expected.lower():
        raise ValueError(f"SHA-256 mismatch: {actual} != {expected}")
    return actual


def audit(fig, component):
    digest = hashlib.sha512(fig.read_bytes()).digest()
    importer = (ROOT / "xtask/import-fig.mjs").read_text(encoding="utf-8")
    pin = re.search(r"const sha512 = '([^']+)'", importer).group(1)
    if base64.b64encode(digest).decode() != pin:
        raise ValueError("Unexpected Fig archive")
    with tarfile.open(fig, "r:gz") as tar:
        pkg = json.load(tar.extractfile("package/package.json"))
        license_text = tar.extractfile("package/LICENSE").read()
        if (pkg["name"], pkg["version"], pkg["license"]) != ("@withfig/autocomplete", "2.675.0", "ISC"):
            raise ValueError("Review updated Fig metadata")
        if not license_text.startswith(b"MIT License") or license_text != (ROOT / "specs/fig/LICENSE").read_bytes():
            raise ValueError("Review Fig license")
        print("Fig", digest.hex(), "package.json ISC, LICENSE MIT", hashlib.sha256(license_text).hexdigest())
    editor = ROOT / "vendor/psreadline"
    lock = json.loads((editor / "upstream.json").read_bytes())
    for version, spec in lock["versions"].items():
        path = ROOT / "target/psreadline-upstream" / f"{version}.zip"
        check(path.read_bytes(), spec["archive_sha256"])
        source, vendor = ("LICENSE", "LICENSE-2.0.0.txt") if version == "2.0.0" else ("License.txt", "LICENSE.txt")
        with ZipFile(path) as archive:
            original = archive.read(f"PSReadLine-{spec['commit']}/{source}")
        checksum = hashlib.sha256(original).hexdigest()
        built = ROOT / "target/private-editor/modules" / version / "PSReadLine" / version / "License.txt"
        check(built.read_bytes(), checksum)
        check((editor / vendor).read_bytes(), checksum)
        print("PSReadLine", version, spec["commit"], checksum)
    conpty = json.loads((ROOT / "vendor/conpty/upstream.json").read_bytes())
    nupkg = ROOT / "target/conpty" / conpty["version"] / "package.nupkg"
    check(nupkg.read_bytes(), conpty["sha256"])
    with ZipFile(nupkg) as archive:
        xml = ET.fromstring(archive.read(next(n for n in archive.namelist() if n.endswith(".nuspec"))))
        if xml.findtext(".//{*}license") != conpty["license"]:
            raise ValueError("ConPTY license expression changed")
        for item in conpty["files"]:
            check(archive.read(item["member"]), item["sha256"])
    print("ConPTY", conpty["version"], conpty["license"], conpty["sha256"])
    dependency = json.loads((ROOT / "scripts/terminal-dependency.json").read_bytes())["terminal_dependency"]
    with ZipFile(component) as archive:
        for member, expected in {dependency["executable_member"]: dependency["executable_sha256"],
                                 **dependency["licenses"]}.items():
            name = Path(member).name
            if archive.namelist().count(name) != 1:
                raise ValueError(f"Missing or duplicate terminal asset {name}")
            print(name, check(archive.read(name), expected))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fig", type=Path)
    parser.add_argument("component", type=Path)
    args = parser.parse_args()
    audit(args.fig, args.component)
