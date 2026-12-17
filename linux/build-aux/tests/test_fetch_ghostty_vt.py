import hashlib
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "packaging" / "fetch-ghostty-vt.sh"

# curl keeps the URL of every call and writes the URL's last word as the file.
CURL = """#!/bin/sh
printf '%s\\n' "$*" >> "$CURL_CALLS"
while [ $# -gt 0 ]; do
    case "$1" in
    -o) out="$2"; shift ;;
    https://*) url="$1" ;;
    esac
    shift
done
printf '%s' "${url##*/}" > "$out"
"""


def digest(text):
    return hashlib.sha256(text.encode()).hexdigest()


class FetchGhosttyVtTest(unittest.TestCase):
    def fetch(self, work, lock):
        tools = work / "bin"
        tools.mkdir()
        curl = tools / "curl"
        curl.write_text(CURL)
        curl.chmod(0o755)
        (work / "ghostty-vt.lock").write_text(lock)
        return subprocess.run(
            ["sh", str(SCRIPT), str(work / "ghostty-vt.lock"), str(work / "out")],
            env=dict(os.environ, PATH=f"{tools}:{os.environ['PATH']}", CURL_CALLS=str(work / "calls")),
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )

    def test_both_tarballs_are_fetched_and_checked(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            lock = (
                f"ghostty-vt-source vt.tar.gz {digest('vt.tar.gz')} https://example.org/vt.tar.gz\n"
                f"ghostty-vt-deps deps.tar.gz {digest('deps.tar.gz')} https://example.org/deps.tar.gz\n"
                "zig-x86_64-linux zig.tar.xz 00 https://example.org/zig.tar.xz\n"
            )

            result = self.fetch(work, lock)

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(sorted(path.name for path in (work / "out").iterdir()), ["deps.tar.gz", "vt.tar.gz"])

    def test_a_tarball_with_another_sha256_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            lock = (
                f"ghostty-vt-source vt.tar.gz {digest('other')} https://example.org/vt.tar.gz\n"
                f"ghostty-vt-deps deps.tar.gz {digest('deps.tar.gz')} https://example.org/deps.tar.gz\n"
            )

            result = self.fetch(Path(directory), lock)

            self.assertEqual(result.returncode, 1)
            self.assertIn("does not have the sha256", result.stderr)

    # build.rs needs both tarballs, so a lock with a record twice and another missing fetches nothing.
    def test_each_record_must_be_there_exactly_once_before_any_download(self):
        source = f"ghostty-vt-source vt.tar.gz {digest('vt.tar.gz')} https://example.org/vt.tar.gz\n"
        deps = f"ghostty-vt-deps deps.tar.gz {digest('deps.tar.gz')} https://example.org/deps.tar.gz\n"
        for lock in (source + source, source, deps + deps + source):
            with self.subTest(lock=lock), tempfile.TemporaryDirectory() as directory:
                work = Path(directory)

                result = self.fetch(work, lock)

                self.assertEqual(result.returncode, 1)
                self.assertIn("exactly one", result.stderr)
                self.assertFalse((work / "calls").exists())


if __name__ == "__main__":
    unittest.main()
