#!/usr/bin/env python3
"""Losslessly optimize PNG payloads embedded inside macOS .icns files.

actool exports standalone .icns icons with eXIf metadata, split IDAT chunks, and
lightly compressed zlib streams. This rewrites each embedded PNG in place using
only the Python standard library: non-visual metadata chunks are dropped, IDAT
chunks are coalesced, and scanlines are recompressed at zlib level 9 without
altering pixel data or color-profile chunks. Non-PNG chunks (such as ARGB ic04
and ic05) are copied verbatim.
"""

from __future__ import annotations

import argparse
import sys
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import struct

ICNS_MAGIC = b"icns"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
STRIPPABLE_PNG_CHUNKS = frozenset({b"eXIf", b"tEXt", b"zTXt", b"iTXt", b"tIME"})
DEFAULT_DIR = Path(__file__).resolve().parents[2] / "TablePro" / "Resources" / "DockIcons"


def parse_icns(data: bytes) -> list[tuple[bytes, bytes]]:
    if len(data) < 8 or data[:4] != ICNS_MAGIC:
        raise ValueError("not an .icns file (bad magic header)")
    total_length = struct.unpack(">I", data[4:8])[0]
    if total_length != len(data):
        raise ValueError(f".icns header length {total_length} does not match file size {len(data)}")
    chunks: list[tuple[bytes, bytes]] = []
    pos = 8
    while pos < total_length:
        if pos + 8 > total_length:
            raise ValueError(f"truncated .icns chunk header at offset {pos}")
        chunk_type, chunk_length = struct.unpack(">4sI", data[pos:pos + 8])
        if chunk_length < 8 or pos + chunk_length > total_length:
            raise ValueError(f"invalid .icns chunk length {chunk_length} for {chunk_type!r} at offset {pos}")
        chunks.append((chunk_type, data[pos + 8:pos + chunk_length]))
        pos += chunk_length
    return chunks


def pack_icns(chunks: list[tuple[bytes, bytes]]) -> bytes:
    total_length = 8 + sum(8 + len(payload) for _, payload in chunks)
    out = bytearray(total_length)
    out[0:4] = ICNS_MAGIC
    struct.pack_into(">I", out, 4, total_length)
    pos = 8
    for chunk_type, payload in chunks:
        chunk_length = 8 + len(payload)
        out[pos:pos + 4] = chunk_type
        struct.pack_into(">I", out, pos + 4, chunk_length)
        out[pos + 8:pos + chunk_length] = payload
        pos += chunk_length
    return bytes(out)


def parse_png(data: bytes) -> list[tuple[bytes, bytes]]:
    if not data.startswith(PNG_SIGNATURE):
        raise ValueError("not a PNG payload")
    chunks: list[tuple[bytes, bytes]] = []
    pos = len(PNG_SIGNATURE)
    while pos < len(data):
        if pos + 12 > len(data):
            raise ValueError(f"truncated PNG chunk header at offset {pos}")
        length, chunk_type = struct.unpack(">I4s", data[pos:pos + 8])
        end = pos + 12 + length
        if end > len(data):
            raise ValueError(f"truncated PNG chunk {chunk_type!r} at offset {pos}")
        payload = data[pos + 8:pos + 8 + length]
        expected_crc = struct.unpack(">I", data[pos + 8 + length:end])[0]
        actual_crc = zlib.crc32(chunk_type + payload) & 0xFFFFFFFF
        if actual_crc != expected_crc:
            raise ValueError(f"corrupt PNG chunk {chunk_type!r}: CRC {actual_crc:#x} != {expected_crc:#x}")
        chunks.append((chunk_type, payload))
        pos = end
        if chunk_type == b"IEND":
            break
    if not chunks or chunks[0][0] != b"IHDR" or chunks[-1][0] != b"IEND":
        raise ValueError("PNG payload missing IHDR or IEND chunk")
    return chunks


def _emit_png_chunk(out: bytearray, chunk_type: bytes, payload: bytes) -> None:
    out.extend(struct.pack(">I", len(payload)))
    out.extend(chunk_type)
    out.extend(payload)
    out.extend(struct.pack(">I", zlib.crc32(chunk_type + payload) & 0xFFFFFFFF))


def optimize_png_bytes(data: bytes) -> tuple[bytes, bool]:
    """Return (optimized_png, had_structural_change).

    had_structural_change is True when non-visual metadata was stripped or
    multiple IDAT chunks were coalesced.
    """
    chunks = parse_png(data)
    kept_before: list[tuple[bytes, bytes]] = []
    kept_after: list[tuple[bytes, bytes]] = []
    idat_parts: list[bytes] = []
    stripped = False

    for chunk_type, payload in chunks:
        if chunk_type == b"IDAT":
            idat_parts.append(payload)
        elif chunk_type in STRIPPABLE_PNG_CHUNKS:
            stripped = True
        elif not idat_parts:
            kept_before.append((chunk_type, payload))
        else:
            kept_after.append((chunk_type, payload))

    had_structural_change = stripped or len(idat_parts) > 1
    raw_scanlines = zlib.decompress(b"".join(idat_parts))

    best_compressed: bytes | None = None
    for strategy in (zlib.Z_DEFAULT_STRATEGY, zlib.Z_FILTERED):
        compressor = zlib.compressobj(9, zlib.DEFLATED, 15, 9, strategy)
        candidate = compressor.compress(raw_scanlines) + compressor.flush()
        if best_compressed is None or len(candidate) < len(best_compressed):
            best_compressed = candidate
    assert best_compressed is not None

    out = bytearray(PNG_SIGNATURE)
    for chunk_type, payload in kept_before:
        _emit_png_chunk(out, chunk_type, payload)
    _emit_png_chunk(out, b"IDAT", best_compressed)
    for chunk_type, payload in kept_after:
        _emit_png_chunk(out, chunk_type, payload)
    rebuilt = bytes(out)

    # Keep the original bytes when there was no structural cleanup and recompression didn't shrink it.
    if not had_structural_change and len(rebuilt) >= len(data):
        return data, False
    return rebuilt, had_structural_change


def optimize_icns_bytes(data: bytes) -> tuple[bytes, bool]:
    """Return (optimized_icns, had_structural_change)."""
    chunks = parse_icns(data)
    # actool writes identical PNGs for paired legacy/Retina slots (e.g. ic08/ic13, ic09/ic14).
    cache: dict[bytes, tuple[bytes, bool]] = {}
    new_chunks: list[tuple[bytes, bytes]] = []
    any_structural_change = False

    for chunk_type, payload in chunks:
        if payload.startswith(PNG_SIGNATURE):
            if payload not in cache:
                cache[payload] = optimize_png_bytes(payload)
            optimized, structural = cache[payload]
            any_structural_change = any_structural_change or structural
            new_chunks.append((chunk_type, optimized))
        else:
            new_chunks.append((chunk_type, payload))

    return pack_icns(new_chunks), any_structural_change


def collect_icns_paths(raw_paths: list[str]) -> list[Path]:
    targets = [Path(p) for p in raw_paths] if raw_paths else [DEFAULT_DIR]
    files: list[Path] = []
    for target in targets:
        if target.is_dir():
            files.extend(sorted(target.glob("*.icns")))
        elif target.is_file():
            files.append(target)
        else:
            raise FileNotFoundError(f"no such file or directory: {target}")
    return files


def needs_optimization(original_len: int, optimized_len: int, structural: bool) -> bool:
    if structural:
        return True
    saved = original_len - optimized_len
    # macOS libz and Ubuntu zlib1g can differ by a few hundred bytes at level 9; ignore tiny deltas in CI.
    return saved > 2048 and original_len > 0 and (saved / original_len) > 0.02


def process_file(path: Path) -> tuple[Path, int, int, bytes, bool]:
    original = path.read_bytes()
    optimized, structural = optimize_icns_bytes(original)
    return path, len(original), len(optimized), optimized, structural


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Losslessly optimize PNGs embedded in macOS .icns files.")
    parser.add_argument("paths", nargs="*", help="Files or directories to scan (default: apple/TablePro/Resources/DockIcons)")
    parser.add_argument("--check", action="store_true", help="Fail without modifying files if any .icns needs optimization")
    args = parser.parse_args(argv)

    try:
        files = collect_icns_paths(args.paths)
    except OSError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1

    if not files:
        print("ok: no .icns files found")
        return 0

    try:
        with ThreadPoolExecutor() as pool:
            results = list(pool.map(process_file, files))
    except ValueError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1

    total_before = 0
    total_after = 0
    offenders: list[tuple[Path, int, int, bool]] = []

    for path, before, after, optimized, structural in results:
        total_before += before
        total_after += after
        if args.check:
            if needs_optimization(before, after, structural):
                offenders.append((path, before, after, structural))
        elif structural or after < before:
            path.write_bytes(optimized)
            print(f"{path}: {before:,} -> {after:,} bytes ({after * 100 / before:.1f}%)")
        else:
            print(f"{path}: {before:,} bytes (already optimal)")

    if args.check:
        if offenders:
            for path, before, after, structural in offenders:
                reason = "contains strippable metadata or split IDAT chunks" if structural else f"can shrink from {before:,} to {after:,} bytes"
                print(f"::error file={path}::{path} is not optimized ({reason}); run python3 apple/scripts/ci/optimize-icns.py", file=sys.stderr)
            return 1
        print(f"ok: {len(files)} .icns file(s) are losslessly optimized ({total_before:,} bytes)")
        return 0

    ratio = total_after * 100 / total_before if total_before else 100.0
    print(f"total: {total_before:,} -> {total_after:,} bytes ({ratio:.1f}%, saved {total_before - total_after:,} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
