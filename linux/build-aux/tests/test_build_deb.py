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
    def test_only_the_download_step_reaches_the_network(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            engine = work / "engine"
            engine.write_text(ENGINE)
            engine.chmod(0o755)
            source = work / "source"
            source.mkdir()
            dsc = source / "tablepro_0.1.0-1.dsc"
            dsc.write_text("Source: tablepro\n")
            (source / "tablepro_0.1.0-1_source.changes").write_text("Distribution: resolute\n")
            calls = work / "calls"
            environment = dict(os.environ, CONTAINER_ENGINE=str(engine), ENGINE_CALLS=str(calls))

            result = subprocess.run(
                ["sh", str(SCRIPT), str(dsc), str(work / "output")],
                env=environment,
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )

            self.assertEqual(result.returncode, 0, result.stderr)
            offline = {}
            for call in calls.read_text().splitlines():
                words = call.split()
                if words[0] == "run":
                    offline[words[words.index("--step") + 1]] = "--network none" in call
            self.assertEqual(offline, {"download": False, "build": True, "check": True})


if __name__ == "__main__":
    unittest.main()
