#!/usr/bin/env python3
"""Counts the test cases in Gradle's JUnit XML reports.

Usage: junit-cases.py [--newer-than <file>] <folder>...

Reads every TEST-*.xml under the folders and prints the counts and the names of the failing tests. With --newer-than, a
report written before that file is left out: Gradle keeps the reports of an earlier run when it skips a test task.

Exit: 0 every case passed, 1 a case failed, 2 no case ran or a report could not be read.
"""

import argparse
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

SHOWN = 10


def reports(folders):
    return sorted(path for folder in folders for path in Path(folder).rglob("TEST-*.xml"))


def tally(paths):
    executed = skipped = 0
    failing, unreadable = [], []
    for path in paths:
        try:
            cases = list(ElementTree.parse(path).iter("testcase"))
        except ElementTree.ParseError as error:
            unreadable.append(f"{path}: {error}")
            continue
        for case in cases:
            if case.find("skipped") is not None:
                skipped += 1
                continue
            executed += 1
            if case.find("failure") is not None or case.find("error") is not None:
                failing.append(f"{case.get('classname')}.{case.get('name')}")
    return executed, skipped, failing, unreadable


def main(arguments):
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("--newer-than", type=Path)
    parser.add_argument("folders", nargs="+")
    options = parser.parse_args(arguments)

    found = reports(options.folders)
    fresh = found
    if options.newer_than:
        started = options.newer_than.stat().st_mtime_ns
        fresh = [path for path in found if path.stat().st_mtime_ns >= started]
    executed, skipped, failing, unreadable = tally(fresh)

    print(f"cases: {executed} executed, {executed - len(failing)} passed, {len(failing)} failed, {skipped} skipped")
    if len(fresh) < len(found):
        print(f"left out: {len(found) - len(fresh)} reports of an earlier run")
    if failing:
        print("failing tests:")
        for name in sorted(failing)[:SHOWN]:
            print(f"  {name}")
        if len(failing) > SHOWN:
            print(f"  … {len(failing) - SHOWN} more, see the log")
    for problem in unreadable:
        print(f"unreadable: {problem}")

    if failing:
        return 1
    return 2 if unreadable or executed == 0 else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
