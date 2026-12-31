import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "cargo-test-run.sh"
PANIC = "thread '<unnamed>' (41771) panicked at src/ui/menu.rs:97:9:\nthe menu needs 181 and has 179\n"


class CargoTestRunTest(unittest.TestCase):
    def run_tests(self, script, *arguments):
        with tempfile.TemporaryDirectory() as directory:
            program = Path(directory) / "fake cargo"
            program.write_text(f"#!/bin/sh\n{script}\n")
            program.chmod(0o755)
            return subprocess.run(
                ["sh", str(SCRIPT), str(program), *arguments],
                check=False,
                capture_output=True,
                text=True,
            )

    def test_a_failure_repeats_its_panic_in_the_last_lines(self):
        result = self.run_tests(
            f"cat >&2 <<'END'\n{PANIC}note: run with `RUST_BACKTRACE=1`\ntest ui::menu::opens ... FAILED\nEND\n"
            "for n in $(seq 1 500); do echo \"test other::t$n ... ok\"; done\nexit 101"
        )

        self.assertEqual(result.returncode, 101)
        self.assertEqual(
            result.stdout.split("Panics in this run:\n")[1],
            f"{PANIC}\ntest ui::menu::opens ... FAILED\n",
        )

    def test_a_pass_adds_nothing_and_keeps_arguments_whole(self):
        result = self.run_tests("printf '%s\\n' \"$@\"", "test", "-p", "a crate")

        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout.splitlines(), ["test", "-p", "a crate"])


if __name__ == "__main__":
    unittest.main()
