import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "packaging" / "build-deb.sh"

# The engine keeps the arguments of every call and starts nothing.
ENGINE = """#!/bin/sh
printf '%s\\n' "$*" >> "$ENGINE_CALLS"
"""


class BuildDebTest(unittest.TestCase):
    def build(self, work, environment=None):
        engine = work / "engine"
        engine.write_text(ENGINE)
        engine.chmod(0o755)
        source = work / "source"
        source.mkdir()
        dsc = source / "tablepro_0.1.0-1.dsc"
        dsc.write_text("Source: tablepro\n")
        (source / "tablepro_0.1.0-1_source.changes").write_text("Distribution: resolute\n")
        calls = work / "calls"
        inherited = {name: value for name, value in os.environ.items() if name != "ZIG_PACKAGES"}
        environment = dict(inherited, CONTAINER_ENGINE=str(engine), ENGINE_CALLS=str(calls), **(environment or {}))

        result = subprocess.run(
            ["sh", str(SCRIPT), str(dsc), str(work / "output")],
            env=environment,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        steps = {}
        for call in calls.read_text().splitlines():
            words = call.split()
            if words[0] == "run":
                steps[words[words.index("--step") + 1]] = call
        return steps

    def test_only_the_download_step_reaches_the_network(self):
        with tempfile.TemporaryDirectory() as directory:
            steps = self.build(Path(directory))

            offline = {step: "--network none" in call for step, call in steps.items()}
            self.assertEqual(offline, {"download": False, "build": True, "check": True})
            self.assertFalse(any("pkg.tablepro.terminal" in call for call in steps.values()))

    # The profile adds zig0.17 to the build dependencies and turns the terminal on in debian/rules.
    def test_zig_packages_reach_every_step_with_the_terminal_profile(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            zig = work / "zig"
            zig.mkdir()

            steps = self.build(work, {"ZIG_PACKAGES": str(zig)})

            self.assertEqual(set(steps), {"download", "build", "check"})
            for step, call in steps.items():
                with self.subTest(step=step):
                    self.assertIn(f"-v {zig}:/zig:ro", call)
                    self.assertIn("-e DEB_BUILD_PROFILES=pkg.tablepro.terminal", call)
                    self.assertLess(call.index("DEB_BUILD_PROFILES"), call.index("ubuntu:resolute"))


if __name__ == "__main__":
    unittest.main()
