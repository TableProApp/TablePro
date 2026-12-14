import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFESTS = [
    ROOT / "build-aux" / "flatpak" / "app.tablepro.TablePro.json",
    ROOT / "build-aux" / "flatpak" / "app.tablepro.TablePro.Devel.json",
]
LINT_EXCEPTIONS = ROOT / "build-aux" / "flatpak" / "lint-exceptions.json"
SYS_CRATE = ROOT.parent / "core" / "crates" / "ghostty-vt-sys"
LOCK = SYS_CRATE / "ghostty-vt.lock"
BUILD_RS = SYS_CRATE / "build.rs"
MAKE_DIST = ROOT / "build-aux" / "packaging" / "make-dist.sh"


def lock_records():
    records = {}
    for line in LOCK.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, file, sha256, url = line.split()
        records[name] = {"file": file, "sha256": sha256, "url": url}
    return records


def module(manifest, name):
    for entry in json.loads(manifest.read_text(encoding="utf-8"))["modules"]:
        if isinstance(entry, dict) and entry.get("name") == name:
            return entry
    return None


class FlatpakTerminalTest(unittest.TestCase):
    # A build from the source tarball has the terminal on by default, and ghostty-vt-sys never downloads.
    def test_the_source_tarball_carries_the_fetch_script(self):
        self.assertIn("scripts/ghostty-vt/fetch.sh", MAKE_DIST.read_text(encoding="utf-8"))

    # core ADR 0132: the Flatpak builds libghostty-vt from the same checked tarballs and Zig as build.rs does.
    def test_the_module_fetches_what_the_lock_pins(self):
        records = lock_records()
        wanted = {
            (records[name]["url"], records[name]["sha256"])
            for name in ("ghostty-vt-source", "ghostty-vt-deps", "zig-x86_64-linux", "zig-aarch64-linux")
        }
        for manifest in MANIFESTS:
            with self.subTest(manifest=manifest.name):
                vt = module(manifest, "libghostty-vt")
                self.assertIsNotNone(vt)
                found = {(source["url"], source["sha256"]) for source in vt["sources"]}
                self.assertEqual(found, wanted)

    def test_the_module_builds_with_the_features_build_rs_asks_for(self):
        features = re.search(r'const VT_FEATURES: &str = "([^"]+)";', BUILD_RS.read_text(encoding="utf-8"))
        self.assertIsNotNone(features)
        for manifest in MANIFESTS:
            with self.subTest(manifest=manifest.name):
                command = " ".join(module(manifest, "libghostty-vt")["build-commands"])
                self.assertIn(f"-Dvt-features={features.group(1)}", command)
                self.assertIn("-Doptimize=ReleaseFast", command)
                self.assertIn("-Dcpu=baseline", command)
                self.assertIn("--system", command)

    def test_the_app_links_the_module_and_comes_after_it(self):
        for manifest in MANIFESTS:
            with self.subTest(manifest=manifest.name):
                names = [
                    entry.get("name") if isinstance(entry, dict) else entry
                    for entry in json.loads(manifest.read_text(encoding="utf-8"))["modules"]
                ]
                self.assertLess(names.index("libghostty-vt"), names.index("tablepro"))
                env = module(manifest, "tablepro")["build-options"]["env"]
                self.assertEqual(env["GHOSTTY_VT_LIB_DIR"], "/app")

    # core ADR 0134 and Linux ADR 0053: the terminal starts its programs on the host through the session helper.
    def test_the_terminal_may_reach_the_host_and_the_linter_knows_why(self):
        exceptions = json.loads(LINT_EXCEPTIONS.read_text(encoding="utf-8"))
        for manifest in MANIFESTS:
            with self.subTest(manifest=manifest.name):
                data = json.loads(manifest.read_text(encoding="utf-8"))
                self.assertIn("--talk-name=org.freedesktop.Flatpak", data["finish-args"])
                self.assertIn("finish-args-flatpak-spawn-access", exceptions[data["id"]])


if __name__ == "__main__":
    unittest.main()
