import io
import os
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "packaging" / "build-rpm.sh"

# Mock keeps the configuration of every call and builds an empty package.
MOCK = """#!/bin/sh
set -eu
printf '%s\\n' "$*" >> "$MOCK_CALLS"
result=""
while [ $# -gt 0 ]; do
    case "$1" in
    -r) cp "$2" "$MOCK_CONFIG" ;;
    --resultdir) result="$2"; shift ;;
    --rebuild)
        mkdir -p "$result"
        touch "$result/tablepro-0.1.0-1.fc44.x86_64.rpm"
        printf 'mock build log\\n' > "$result/build.log"
        ;;
    esac
    shift
done
"""

RPMBUILD = """#!/bin/sh
set -eu
printf '%s\\n' "$*" >> "$RPMBUILD_CALLS"
build_top=${2#_topdir }
mkdir -p "$build_top/SRPMS"
touch "$build_top/SRPMS/tablepro.src.rpm"
"""


class BuildRpmTest(unittest.TestCase):
    def build(self, work, environment=None):
        tools = work / "bin"
        tools.mkdir()
        for name, script in {
            "mock": MOCK,
            "rpmbuild": RPMBUILD,
            "dnf": "#!/bin/sh\nexit 0\n",
            "rpmlint": "#!/bin/sh\nexit 0\n",
            "rpm": "#!/bin/sh\necho 44\n",
            "uname": "#!/bin/sh\necho x86_64\n",
            "ip": "#!/bin/sh\nexit 0\n",
            "unshare": "#!/bin/sh\nshift\nexec \"$@\"\n",
            "createrepo_c": "#!/bin/sh\nls \"$1\" > \"$REPOSITORY\"\n",
            "install": "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$INSTALLED\"\n",
        }.items():
            tool = tools / name
            tool.write_text(script)
            tool.chmod(0o755)
        source = work / "tablepro-0.1.0.tar.xz"
        vendor = work / "tablepro-0.1.0-vendor.tar.xz"
        with tarfile.open(source, "w:xz") as archive:
            spec = b"Name: tablepro\n"
            entry = tarfile.TarInfo("tablepro-0.1.0/linux/build-aux/rpm/tablepro.spec")
            entry.size = len(spec)
            archive.addfile(entry, io.BytesIO(spec))
        vendor.touch()
        environment = dict(
            {name: value for name, value in os.environ.items() if name != "ZIG_PACKAGES"},
            PATH=f"{tools}:{os.environ['PATH']}",
            MOCK_CALLS=str(work / "calls"),
            MOCK_CONFIG=str(work / "mock.cfg"),
            RPMBUILD_CALLS=str(work / "rpmbuild-calls"),
            REPOSITORY=str(work / "repository"),
            INSTALLED=str(work / "installed"),
            **(environment or {}),
        )

        result = subprocess.run(
            ["sh", str(SCRIPT), str(source), str(vendor), str(work / "output")],
            env=environment,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        return (work / "calls").read_text().splitlines(), (work / "rpmbuild-calls").read_text().splitlines()

    def test_every_mock_call_builds_through_ccache_in_the_stock_chroot(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)

            mock_calls, rpmbuild_calls = self.build(work)

            self.assertEqual(len(mock_calls), 3)
            self.assertTrue(all(call.startswith("-r ") and ".cfg " in call for call in mock_calls))
            self.assertFalse(any("terminal" in call for call in mock_calls + rpmbuild_calls))
            lines = (work / "mock.cfg").read_text().splitlines()
            self.assertEqual(lines[0], "include('fedora-44-x86_64.cfg')")
            self.assertIn("config_opts['plugin_conf']['ccache_enable'] = True", lines)
            self.assertIn(
                "config_opts['environment']['PATH'] = '/usr/lib64/ccache:' + config_opts['environment']['PATH']",
                lines,
            )

    def test_skip_tests_builds_without_the_check_section(self):
        for value in ["", "1"]:
            with self.subTest(value=value), tempfile.TemporaryDirectory() as directory:
                mock_calls, _ = self.build(Path(directory), {"SKIP_TESTS": value})

                self.assertEqual([" --without check " in call for call in mock_calls], [bool(value)] * 3)

    def test_zig_comes_from_copr_checked_against_the_committed_key(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)

            self.build(work)

            lines = (work / "mock.cfg").read_text().splitlines()
            copr = "https://download.copr.fedorainfracloud.org/results/@tablepro/zig/fedora-44-x86_64/"
            self.assertIn(f"baseurl={copr}", lines)
            self.assertIn("gpgcheck=1", lines)
            self.assertIn("gpgkey=file:///etc/pki/mock/RPM-GPG-KEY-tablepro-zig", lines)
            key, target = (work / "installed").read_text().splitlines()[-2:]
            self.assertTrue(Path(key).is_file(), key)
            self.assertEqual(target, "/etc/pki/mock/RPM-GPG-KEY-tablepro-zig")

    def test_zig_packages_replace_copr_with_a_local_repository(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            zig = work / "zig"
            zig.mkdir()
            for name in ["zig0.17-0.17.1-1.fc44.x86_64.rpm", "zig0.17-0.17.1-1.fc44.src.rpm",
                         "zig0.17-debuginfo-0.17.1-1.fc44.x86_64.rpm", "zig0.17-0.17.1-1.fc45.x86_64.rpm"]:
                (zig / name).touch()

            mock_calls, rpmbuild_calls = self.build(work, {"ZIG_PACKAGES": str(zig)})

            self.assertEqual((work / "repository").read_text().split(), ["zig0.17-0.17.1-1.fc44.x86_64.rpm"])
            self.assertEqual((len(rpmbuild_calls), len(mock_calls)), (1, 3))
            self.assertEqual({call.split()[0] for call in mock_calls}, {"-r"})
            self.assertEqual(len({call.split()[1] for call in mock_calls}), 1)
            config = (work / "mock.cfg").read_text()
            self.assertRegex(config, r"(?m)^baseurl=file:///.+/zig-repo$")
            self.assertNotIn("copr", config)
            self.assertFalse((work / "installed").exists())


if __name__ == "__main__":
    unittest.main()
