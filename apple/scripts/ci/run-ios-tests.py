#!/usr/bin/env python3
"""Run the iOS app's tests, and once more on a new simulator when the first one died before any test ran.

On the CI runners CoreSimulator can die while xcodebuild installs or launches the test host, for example with
"(ipc/mig) server died". The run then fails with no test executed, which says nothing about the code. A run that
executed a test keeps its result, whatever it is.

Usage:
    python3 scripts/ci/run-ios-tests.py <simulator UDID>
"""

from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
from pathlib import Path

RESULT = Path("iOS.xcresult")
# Kept for the uploaded artifact. The summary reads only RESULT.
DIED = Path("iOS-simulator-died.xcresult")
BOOT = Path(__file__).with_name("boot-ios-simulator.py")

SPEC = importlib.util.spec_from_file_location(
    "xcresult_cases", Path(__file__).parents[1] / "lib" / "xcresult-cases.py")
xcresult = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(xcresult)


def run_tests(udid):
    return subprocess.run([
        "xcodebuild", "test-without-building",
        "-project", "TableProMobile/TableProMobile.xcodeproj", "-scheme", "TableProMobile",
        "-destination", f"id={udid}", "-only-testing:TableProMobileTests",
        "-parallel-testing-enabled", "NO", "-clonedSourcePackagesDirPath", os.path.expanduser("~/.spm-cache-ios"),
        "-skipPackagePluginValidation", "-resultBundlePath", str(RESULT),
    ]).returncode


def executed_tests():
    return sum(case.result not in (xcresult.SKIPPED, xcresult.RUNNER) for case in xcresult.cases_of(RESULT))


def new_simulator(old):
    subprocess.run(["xcrun", "simctl", "shutdown", old], timeout=120, check=False)
    boot = subprocess.run([sys.executable, str(BOOT)], stdout=subprocess.PIPE, text=True)
    return boot.stdout.strip() if boot.returncode == 0 else None


def main(arguments):
    if len(arguments) != 1:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    udid = arguments[0]
    status = run_tests(udid)
    if status == 0 or executed_tests():
        return status
    print("::warning title=Simulator died::No iOS test ran on the first simulator, so they run on a new one", flush=True)
    if RESULT.exists():
        RESULT.rename(DIED)
    try:
        udid = new_simulator(udid)
    except subprocess.TimeoutExpired:
        udid = None
    return run_tests(udid) if udid else status


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
