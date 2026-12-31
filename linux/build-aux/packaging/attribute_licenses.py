#!/usr/bin/env python3
# Fills the copyright holder into the SPDX template text cargo-about writes
# for a crate that declares a license but ships no license file, in the
# crate or its repository. The template names no holder, so the notice
# would read "Copyright (c) <year> <copyright holders>". This takes the
# holders from the crate's authors in cargo metadata, the same source the
# Debian copyright file uses. update-third-party-licenses.sh lists which
# crates reach here in its fallback check; every other textless crate still
# fails that check.

import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import bundled_licenses  # noqa: E402

PLACEHOLDER = "Copyright (c) <year> <copyright holders>"
# The "- name version" lines of a license block in THIRD-PARTY-NOTICE.md.
USED_BY = re.compile(r"^- (\S+) (\S+)$", re.MULTILINE)


def authors_by_crate(metadata):
    found = {}
    for package in metadata["packages"]:
        names = [author.strip() for author in package.get("authors") or [] if author.strip()]
        found[(package["name"], package["version"])] = names
    return found


def holders(authors, crates):
    found = []
    for name, version in crates:
        for holder in authors.get((name, version)) or [f"the {name} authors"]:
            if holder not in found:
                found.append(holder)
    return "Copyright (c) " + ", ".join(found)


def fix_json(data, authors):
    for record in data["licenses"]:
        if PLACEHOLDER not in record["text"]:
            continue
        crates = [(used["crate"]["name"], used["crate"]["version"]) for used in record["used_by"]]
        record["text"] = record["text"].replace(PLACEHOLDER, holders(authors, crates))


def fix_notice(notice, authors):
    blocks = notice.split("\n### ")
    for i, block in enumerate(blocks[1:], start=1):
        if PLACEHOLDER not in block:
            continue
        blocks[i] = block.replace(PLACEHOLDER, holders(authors, USED_BY.findall(block)))
    return "\n### ".join(blocks)


def main(argv=None):
    parser = argparse.ArgumentParser(description="Attribute the template license text for crates that ship none.")
    parser.add_argument("--licenses", required=True)
    parser.add_argument("--notice", required=True)
    parser.add_argument("--metadata", required=True)
    args = parser.parse_args(argv)

    try:
        authors = authors_by_crate(json.loads(Path(args.metadata).read_text(encoding="utf-8")))
        licenses = Path(args.licenses)
        notice = Path(args.notice)
        data = json.loads(licenses.read_text(encoding="utf-8"))
        fix_json(data, authors)
        fixed_notice = fix_notice(notice.read_text(encoding="utf-8"), authors)
    except (OSError, KeyError, ValueError) as error:
        print(f"attribute_licenses.py: {error}", file=sys.stderr)
        return 1

    licenses.write_text(bundled_licenses.render_json(data), encoding="utf-8")
    notice.write_text(fixed_notice, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
