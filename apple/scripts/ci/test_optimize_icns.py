#!/usr/bin/env python3
"""Fixture tests for optimize-icns.py."""

from __future__ import annotations

import importlib.util
import struct
import tempfile
import unittest
import zlib
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("optimize_icns", Path(__file__).with_name("optimize-icns.py"))
assert SPEC is not None and SPEC.loader is not None
opt = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(opt)


def make_png_chunk(chunk_type: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(chunk_type + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + chunk_type + payload + struct.pack(">I", crc)


def make_test_png(width: int = 32, height: int = 32, with_metadata: bool = True, split_idat: bool = True) -> tuple[bytes, bytes]:
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    # Construct deterministic RGBA scanlines with low-entropy patterns so zlib level 9 beats level 1.
    row = bytes([0]) + (b"\x10\x40\x80\xff" * (width // 2)) + (b"\x11\x41\x81\xff" * (width - width // 2))
    raw_scanlines = row * height
    compressed = zlib.compress(raw_scanlines, level=1)

    parts = [opt.PNG_SIGNATURE, make_png_chunk(b"IHDR", ihdr), make_png_chunk(b"sRGB", b"\x00")]
    if with_metadata:
        parts.append(make_png_chunk(b"eXIf", b"MM\x00*\x00\x00\x00\x08" + b"\x00" * 40))
        parts.append(make_png_chunk(b"tEXt", b"Software\x00actool"))
    if split_idat:
        mid = len(compressed) // 2
        parts.append(make_png_chunk(b"IDAT", compressed[:mid]))
        parts.append(make_png_chunk(b"IDAT", compressed[mid:]))
    else:
        parts.append(make_png_chunk(b"IDAT", compressed))
    parts.append(make_png_chunk(b"IEND", b""))
    return b"".join(parts), raw_scanlines


class OptimizeIcnsTests(unittest.TestCase):
    def test_optimizes_png_preserves_pixels_and_non_png_chunks(self):
        png_data, expected_scanlines = make_test_png(width=64, height=64, with_metadata=True, split_idat=True)
        non_png_payload = b"ARGB\x91\x00\x00\x15raw-icon-bytes"
        original_icns = opt.pack_icns([
            (b"ic04", non_png_payload),
            (b"ic08", png_data),
            (b"ic13", png_data),
        ])

        optimized_icns, structural = opt.optimize_icns_bytes(original_icns)
        self.assertTrue(structural)
        self.assertLess(len(optimized_icns), len(original_icns))

        chunks = opt.parse_icns(optimized_icns)
        self.assertEqual([ctype for ctype, _ in chunks], [b"ic04", b"ic08", b"ic13"])
        self.assertEqual(chunks[0][1], non_png_payload)
        self.assertEqual(chunks[1][1], chunks[2][1])

        png_chunks = opt.parse_png(chunks[1][1])
        chunk_types = [ctype for ctype, _ in png_chunks]
        self.assertEqual(chunk_types, [b"IHDR", b"sRGB", b"IDAT", b"IEND"])
        idat = next(payload for ctype, payload in png_chunks if ctype == b"IDAT")
        self.assertEqual(zlib.decompress(idat), expected_scanlines)

    def test_cli_check_fails_before_and_passes_after_optimize(self):
        png_data, _ = make_test_png(width=64, height=64, with_metadata=True, split_idat=True)
        raw_icns = opt.pack_icns([(b"ic10", png_data)])
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "sample.icns"
            path.write_bytes(raw_icns)

            self.assertEqual(opt.main(["--check", str(path)]), 1)
            self.assertEqual(opt.main([str(path)]), 0)
            self.assertEqual(opt.main(["--check", str(path)]), 0)

            after_first = path.read_bytes()
            self.assertEqual(opt.main([str(path)]), 0)
            self.assertEqual(path.read_bytes(), after_first)

    def test_malformed_icns_raises_value_error(self):
        with self.assertRaises(ValueError):
            opt.parse_icns(b"nope1234")
        with self.assertRaises(ValueError):
            opt.parse_icns(b"icns" + struct.pack(">I", 999) + b"abcd")


if __name__ == "__main__":
    unittest.main()
