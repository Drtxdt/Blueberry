"""Path handling for native packages built on Windows and Linux."""
import json
from pathlib import Path, PurePosixPath, PureWindowsPath
import runpy
import unittest


BUILD = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/build-release.py"))
FLAGS = BUILD["build_flags"]
CHECK = BUILD["check_paths"]


class ReleasePathTests(unittest.TestCase):
    def test_target_flags_keep_specific_maps_last_and_paths_intact(self):
        home = PureWindowsPath("C:/build space/开发")
        cargo = home / "cache=one"
        root = home / "source"
        host = "x86_64-pc-windows-msvc"
        text = FLAGS(host, [(root, "src"), (home, "home"), (cargo, "deps")])
        key, values = text.split("=", 1)
        self.assertEqual(key, f"target.{host}.rustflags")
        self.assertEqual(json.loads(values), [
            f"--remap-path-prefix={home}=home",
            f"--remap-path-prefix={root}=src",
            f"--remap-path-prefix={cargo}=deps",
        ])

    def test_binary_check_includes_wide_strings_and_embedded_modules(self):
        private = PureWindowsPath("C:/Users/synthetic-user")
        for path in (str(private / "module.pdb"), private.as_posix() + "/registry/src/lib.rs"):
            for encoding in ("utf8", "utf-16-le"):
                with self.subTest(path=path, encoding=encoding):
                    data = b"MZ\x00" + path.upper().encode(encoding) + b"\x00"
                    with self.assertRaisesRegex(ValueError, "local path") as error:
                        CHECK(data, [(private, "home")])
                    self.assertNotIn("synthetic-user", str(error.exception))

    def test_directory_boundary_and_filesystem_root(self):
        base = PurePosixPath("/opt/build")
        paths = [(base, "src"), (PurePosixPath("/"), "home")]
        CHECK(b"/opt/builder/main.rs\0blueberry-build/src/main.rs", paths)
        self.assertNotIn("=home", FLAGS("x86_64-unknown-linux-gnu", paths))
        with self.assertRaises(ValueError):
            CHECK(b"\x01/opt/build/src/main.rs", paths)


if __name__ == "__main__":
    unittest.main()
