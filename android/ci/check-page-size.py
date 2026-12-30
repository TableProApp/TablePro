#!/usr/bin/env python3
"""Fails when a 64-bit library cannot load on a phone with 16 KB memory pages, which Google Play refuses.

Usage: check-page-size.py <file.so|file.apk|file.aab|folder>...

Every loadable segment has to be aligned to 16 KB, and so does a library an APK stores uncompressed, since the phone maps
it from the APK: https://developer.android.com/guide/practices/page-sizes
"""

import struct
import sys
import zipfile
from pathlib import Path

PAGE = 16 * 1024
PT_LOAD = 1


def elf_problem(data):
    if data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        return "is not a 64-bit little-endian library"
    table, = struct.unpack_from("<Q", data, 32)
    entry_size, entries = struct.unpack_from("<HH", data, 54)
    for index in range(entries):
        entry = table + index * entry_size
        kind, = struct.unpack_from("<I", data, entry)
        alignment, = struct.unpack_from("<Q", data, entry + 48)
        if kind == PT_LOAD and alignment % PAGE != 0:
            return f"has a segment aligned to {alignment} bytes"
    return None


def stored_offset(archive, entry):
    archive.fp.seek(entry.header_offset + 26)
    name_length, extra_length = struct.unpack("<HH", archive.fp.read(4))
    return entry.header_offset + 30 + name_length + extra_length


def libraries(path):
    """Each library as its name and what is wrong with it, or None."""
    if path.is_dir():
        for library in sorted(path.rglob("*.so")):
            yield str(library), elf_problem(library.read_bytes())
    elif path.suffix == ".so":
        yield str(path), elf_problem(path.read_bytes())
    else:
        with zipfile.ZipFile(path) as archive:
            for entry in archive.infolist():
                if not entry.filename.endswith(".so"):
                    continue
                problem = elf_problem(archive.read(entry))
                if problem is None and path.suffix == ".apk" and entry.compress_type == zipfile.ZIP_STORED:
                    offset = stored_offset(archive, entry)
                    if offset % PAGE != 0:
                        problem = f"starts at byte {offset} of the APK, off a 16 KB boundary"
                yield f"{path}!{entry.filename}", problem


def main(arguments):
    if not arguments:
        sys.exit(__doc__)
    found = [library for argument in arguments for library in libraries(Path(argument))]
    if not found:
        print("::error title=Page size::no library to check")
        return 1
    failed = False
    for name, problem in found:
        if problem is None:
            print(f"16 KB: {name}")
        else:
            failed = True
            print(f"::error title=Page size::{name} {problem}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
