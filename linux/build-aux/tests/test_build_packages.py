import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "packaging" / "build-packages.sh"
# build-packages.sh builds from the committed tree, which a source tarball's build has neither Git nor a repository
# for. A worktree's .git is a file.
CHECKOUT = shutil.which("git") is not None and (SCRIPT.parents[3] / ".git").exists()

# The engine keeps the arguments of every call, and makes the folders the next steps read: the tarballs' and, for
# the source packages, one for resolute.
ENGINE = """#!/bin/sh
printf '%s\\n' "$*" >> "$ENGINE_CALLS"
for word in "$@"; do
    case "$word" in
    */sources) mkdir -p "$word" ;;
    */source)
        mkdir -p "$word"
        printf 'Distribution: resolute\\n' > "$word/tablepro_0.1.0-1_source.changes"
        printf 'Source: tablepro\\n' > "$word/tablepro_0.1.0-1.dsc"
        ;;
    esac
done
"""


@unittest.skipUnless(CHECKOUT, "requires a Git checkout")
class BuildPackagesTest(unittest.TestCase):
    def build(self, work, environment=None):
        engine = work / "engine"
        engine.write_text(ENGINE)
        engine.chmod(0o755)
        calls = work / "calls"
        inherited = {name: value for name, value in os.environ.items() if name != "ZIG_PACKAGES"}
        environment = dict(inherited, CONTAINER_ENGINE=str(engine), ENGINE_CALLS=str(calls), **(environment or {}))

        result = subprocess.run(
            ["sh", str(SCRIPT), "all", str(work / "output")],
            env=environment,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        return calls.read_text().splitlines()

    def test_each_package_is_smoke_tested_and_takes_the_published_zig(self):
        with tempfile.TemporaryDirectory() as directory:
            calls = self.build(Path(directory))

            smoke = [call for call in calls if "smoke-test.sh" in call]
            self.assertEqual(len(smoke), 2)
            self.assertFalse(any("ZIG_PACKAGES" in call or ":/zig:ro" in call for call in calls))

    # The .deb takes the folder from the environment build-deb.sh runs in, and the .rpm from its container's.
    def test_zig_packages_reach_both_builds(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            zig = work / "zig"
            zig.mkdir()

            calls = self.build(work, {"ZIG_PACKAGES": str(zig)})

            rpm = [call for call in calls if "build-rpm.sh" in call]
            self.assertEqual(len(rpm), 1)
            self.assertIn("-e ZIG_PACKAGES=/zig", rpm[0])
            self.assertIn(f"-v {zig}:/zig:ro", rpm[0])
            deb = [call for call in calls if "--step build" in call]
            self.assertEqual(len(deb), 1)
            self.assertIn(f"-v {zig}:/zig:ro", deb[0])
            smoke = [call for call in calls if "smoke-test.sh" in call]
            self.assertEqual(len(smoke), 2)


if __name__ == "__main__":
    unittest.main()
