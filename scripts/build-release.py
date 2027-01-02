"""Build native release binaries without embedding the builder's local directories."""

import argparse
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def source_roots():
    home = Path.home()
    return [
        (home, "blueberry-build/home"),
        (Path(os.getenv("CARGO_HOME") or home / ".cargo"), "blueberry-build/cargo"),
        (Path(os.getenv("RUSTUP_HOME") or home / ".rustup"), "blueberry-build/rustup"),
        (ROOT, "blueberry-build/blueberry"),
    ]


def build_flags(host, roots):
    # Target arrays extend .cargo/config.toml, including Windows +crt-static.
    # The compiler uses the last matching prefix, so put specific ones last.
    flags = []
    for path, alias in sorted(roots, key=lambda item: len(item[0].parts)):
        if path.parent != path:
            flags.append(f"--remap-path-prefix={path}={alias}")
    return f"target.{host}.rustflags=" + json.dumps(flags, ensure_ascii=False)


def check_paths(data, roots):
    # A linker, managed resource or RUSTFLAGS override can bypass rustc's
    # remapping. Check the actual output and keep host paths out of errors.
    normalized = data.replace(b"\\", b"/").lower()
    for path, alias in roots:
        if path.parent == path:
            continue
        prefix = path.as_posix().rstrip("/") + "/"
        if any(prefix.encode(enc).replace(b"\\", b"/").lower() in normalized for enc in ("utf8", "utf-16-le")):
            raise ValueError(f"Release binary contains a local path for {alias}. "
                             "Check build flags and rebuild embedded modules.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probes", action="store_true", help="Also build the Windows benchmark probes")
    args = parser.parse_args()
    version = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True)
    host, = [s.removeprefix("host: ") for s in version.splitlines() if s.startswith("host: ")]
    roots = []
    for path, alias in source_roots():
        original = path if path.is_absolute() else ROOT / path
        for location in dict.fromkeys((original, original.resolve())):
            roots.append((location, alias))
    targets = {"blueberry": "bin"}
    if args.probes:
        targets.update(comparison_probe="example", console_attributes_probe="example")
    command = ["cargo", "--config", build_flags(host, roots), "build", "--locked", "--release",
               "--message-format=json-render-diagnostics"]
    for name, kind in targets.items():
        command.extend(["--" + kind, name])
    messages = subprocess.check_output(command, cwd=ROOT)
    seen = set()
    for raw in messages.splitlines():
        item = json.loads(raw)
        if item["reason"] != "compiler-artifact" or not item.get("executable"):
            continue
        name = item["target"]["name"]
        if name in targets and targets[name] in item["target"]["kind"]:
            check_paths(Path(item["executable"]).read_bytes(), roots)
            seen.add(name)
    if seen != set(targets):
        raise ValueError("Missing Cargo executable for release path verification")
    print("Verified release paths for " + ", ".join(sorted(seen)))


if __name__ == "__main__":
    main()
