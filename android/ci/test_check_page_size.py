#!/usr/bin/env python3
"""Tests check-page-size.py on small ELF headers and archives."""

import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("check-page-size.py")


def library(*alignments, bits=2):
    header = struct.pack("<4sBB10x", b"\x7fELF", bits, 1)
    header += struct.pack("<HHIQQQIHHHHHH", 3, 183, 1, 0, 64, 0, 0, 64, 56, len(alignments) + 1, 0, 0, 0)
    # The first segment is a note: only the ones the phone loads have to be aligned.
    segments = [struct.pack("<IIQQQQQQ", kind, 0, 0, 0, 0, 0, 0, alignment)
                for kind, alignment in [(4, 4), *((1, alignment) for alignment in alignments)]]
    return header + b"".join(segments)


class CheckPageSizeTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)

    def check(self, path):
        result = subprocess.run([sys.executable, str(SCRIPT), str(path)], capture_output=True, text=True, check=False)
        return result.returncode, result.stdout

    def archive(self, name, data, compression, offset=None):
        path = self.folder / name
        entry = zipfile.ZipInfo("lib/arm64-v8a/libtablepro_ffi.so")
        entry.compress_type = compression
        if offset is not None:
            entry.extra = b"\0" * (offset - 30 - len(entry.filename))
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr(entry, data)
        return path

    def test_a_library_on_16_kb_or_larger_pages_passes(self):
        path = self.folder / "lib.so"
        path.write_bytes(library(0x4000, 0x10000))
        self.assertEqual(self.check(path)[0], 0)
        self.assertEqual(self.check(self.folder)[0], 0)

    def test_one_4_kb_segment_fails(self):
        path = self.folder / "lib.so"
        path.write_bytes(library(0x4000, 0x1000))
        code, out = self.check(path)
        self.assertEqual(code, 1)
        self.assertIn("has a segment aligned to 4096 bytes", out)

    def test_a_32_bit_library_fails(self):
        path = self.folder / "lib.so"
        path.write_bytes(library(0x4000, bits=1))
        self.assertEqual(self.check(path)[0], 1)

    def test_an_apk_stores_its_library_on_a_16_kb_boundary(self):
        good = self.archive("good.apk", library(0x4000), zipfile.ZIP_STORED, offset=0x4000)
        self.assertEqual(self.check(good)[0], 0)
        bad = self.archive("bad.apk", library(0x4000), zipfile.ZIP_STORED, offset=0x1000)
        code, out = self.check(bad)
        self.assertEqual(code, 1)
        self.assertIn("starts at byte 4096 of the APK", out)

    def test_a_compressed_library_is_checked_for_its_segments_only(self):
        self.assertEqual(self.check(self.archive("app.aab", library(0x4000), zipfile.ZIP_DEFLATED))[0], 0)
        self.assertEqual(self.check(self.archive("old.apk", library(0x1000), zipfile.ZIP_DEFLATED))[0], 1)

    def test_nothing_to_check_fails(self):
        self.assertEqual(self.check(self.folder)[0], 1)


if __name__ == "__main__":
    unittest.main()
