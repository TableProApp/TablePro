import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFESTS = [
    ROOT / "build-aux" / "flatpak" / "app.tablepro.TablePro.json",
    ROOT / "build-aux" / "flatpak" / "app.tablepro.TablePro.Devel.json",
]
POLICY_SOURCE = ROOT / "crates" / "platform" / "src" / "policy.rs"
DATA_MESON = ROOT / "data" / "meson.build"


class FlatpakPolicyExtensionTest(unittest.TestCase):
    # core ADR 0044, App configuration: the admin links the extension to /etc/tablepro, and Flatpak mounts it where
    # the app reads its policy.
    def test_each_manifest_declares_the_policy_extension_the_admin_installs_by_hand(self):
        for manifest in MANIFESTS:
            with self.subTest(manifest=manifest.name):
                extensions = json.loads(manifest.read_text(encoding="utf-8")).get("add-extensions", {})
                self.assertEqual(
                    extensions.get("app.tablepro.TablePro.Policy"),
                    {"directory": "etc/tablepro", "version": "1", "no-autodownload": True},
                )

    def test_the_app_reads_the_policy_where_the_extension_is_mounted(self):
        found = re.search(r'FLATPAK_POLICY_DIR: &str = "([^"]+)"', POLICY_SOURCE.read_text(encoding="utf-8"))
        self.assertIsNotNone(found)
        self.assertEqual(found.group(1), "/app/" + "etc/tablepro")

    # /app is read-only at run time, so the mount point has to be in the build.
    def test_the_flatpak_build_installs_the_mount_point(self):
        meson = DATA_MESON.read_text(encoding="utf-8")
        self.assertRegex(meson, r"install_emptydir\(get_option\('sysconfdir'\) / 'tablepro'\)")


if __name__ == "__main__":
    unittest.main()
