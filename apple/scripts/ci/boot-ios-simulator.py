#!/usr/bin/env python3
"""Create an iPhone simulator on the iOS runtime of the selected Xcode's iOS Simulator SDK, boot it, and print its UDID.

The runtime is the one whose version is the SDK's, and the device type is the first iPhone that runtime supports.
A model name picked by hand can exist only on a runtime the selected Xcode was not built for: on xcode-27, Xcode
27.1's iOS 27.1 runtime has the iPhone Duo only, and the iPhone 18 Pro is on iOS 27.0 and on the iOS 27.2 runtime
that the image registers twice and unmounts mid-job (actions/runner-images#14946).

Usage:
    python3 scripts/ci/boot-ios-simulator.py
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import time

IOS_RUNTIME = "com.apple.CoreSimulator.SimRuntime.iOS-"
# Under the workflow step's 20-minute limit, with room for the runtime list printed on failure.
BUDGET = 15 * 60
BOOT_TIMEOUT = 300
# Right after a first boot on the 3-core runner, CoreSimulatorService takes over 30 s to answer a list.
SIMCTL_TIMEOUT = 120
RETRY_SECONDS = 5
# simdiskimaged unmounts a duplicate runtime 20 to 60 s after a mount or a boot (actions/runner-images#14946).
SETTLE_SECONDS = 60
# A runtime that simdiskimaged unmounted can be missing from the list for two minutes and more.
REMOUNT_SECONDS = 90
BOOT_ATTEMPTS = 2


def log(text):
    print(text, file=sys.stderr, flush=True)


def time_left(deadline, limit):
    return max(min(limit, deadline - time.monotonic()), 1)


def capture(arguments, deadline):
    try:
        result = subprocess.run(arguments, capture_output=True, text=True,
                                timeout=time_left(deadline, SIMCTL_TIMEOUT))
    except subprocess.TimeoutExpired:
        log(f"{' '.join(arguments)} did not answer in time")
        return None
    if result.returncode != 0:
        log(f"{' '.join(arguments)} exited {result.returncode}: {result.stderr.strip()}")
        return None
    return result.stdout


def show(arguments, deadline, limit=SIMCTL_TIMEOUT):
    try:
        return subprocess.run(arguments, stdout=sys.stderr, stderr=sys.stderr,
                              timeout=time_left(deadline, limit)).returncode
    except subprocess.TimeoutExpired:
        log(f"{' '.join(arguments)} did not answer in time")
        return None


# A list that does not answer is CoreSimulatorService being busy, not an answer, so it is asked again.
def simctl_list(kind, deadline):
    while time.monotonic() < deadline:
        text = capture(["xcrun", "simctl", "list", "-j", kind], deadline)
        if text is not None:
            try:
                return json.loads(text)
            except ValueError:
                log(f"xcrun simctl list {kind} printed no JSON: {text[:200]}")
        time.sleep(RETRY_SECONDS)
    return None


def version(text):
    return tuple(int(part) for part in text.split(".") if part.isdigit())


def mounted(runtime):
    return runtime.get("isAvailable") and os.path.isdir(runtime.get("bundlePath", ""))


def sdk_runtimes(sdk, runtimes):
    return [
        runtime for runtime in runtimes.get("runtimes", [])
        if runtime.get("identifier", "").startswith(IOS_RUNTIME) and version(runtime.get("version", ""))[:2] == sdk[:2]
    ]


def newest_mounted(candidates):
    return max((runtime for runtime in candidates if mounted(runtime)),
               key=lambda runtime: version(runtime["version"]), default=None)


# The mounted runtime of the SDK, and every runtime of that version. None for the list when simctl does not answer.
def find_runtime(sdk, deadline):
    remounted_until = None
    while True:
        runtimes = simctl_list("runtimes", deadline)
        if runtimes is None:
            return None, None
        candidates = sdk_runtimes(sdk, runtimes)
        runtime = newest_mounted(candidates)
        if runtime is not None:
            return runtime, candidates
        if remounted_until is None:
            log("No runtime of the SDK is mounted, so simctl is asked to mount them again")
            show(["xcrun", "simctl", "runtime", "scan-and-mount"], deadline)
            remounted_until = min(time.monotonic() + REMOUNT_SECONDS, deadline)
        elif time.monotonic() >= remounted_until:
            return None, candidates
        else:
            time.sleep(RETRY_SECONDS)


def describe(runtime):
    if not runtime.get("isAvailable"):
        return runtime.get("availabilityError") or "unavailable"
    return f"bundle not mounted at {runtime.get('bundlePath')}"


def device_state(udid, deadline):
    devices = simctl_list("devices", deadline)
    if devices is None:
        return None
    return next((device.get("state", "") for entries in devices.get("devices", {}).values()
                 for device in entries if device.get("udid") == udid), "gone")


def boots(udid, runtime, deadline):
    if show(["xcrun", "simctl", "bootstatus", udid, "-b"], deadline - SETTLE_SECONDS, BOOT_TIMEOUT) != 0:
        log(f"{udid} did not boot")
        return False
    time.sleep(SETTLE_SECONDS)
    state = device_state(udid, deadline)
    if state is None:
        log(f"CoreSimulatorService stopped answering after {udid} booted")
        return False
    if state != "Booted":
        log(f"{udid} is {state} {SETTLE_SECONDS} s after its boot")
        return False
    if not os.path.isdir(runtime["bundlePath"]):
        log(f"{udid} booted, then its runtime was unmounted from {runtime['bundlePath']}")
        return False
    return True


def fail(message):
    log(f"::error::{message}. xcrun simctl list runtimes:")
    show(["xcrun", "simctl", "list", "runtimes"], time.monotonic() + SIMCTL_TIMEOUT)
    return 1


def main(arguments):
    if arguments:
        log(__doc__.strip())
        return 2
    deadline = time.monotonic() + BUDGET
    # Shows a runtime registered twice, which simdiskimaged later unmounts.
    show(["xcrun", "simctl", "runtime", "list"], deadline)
    sdk_text = (capture(["xcrun", "--sdk", "iphonesimulator", "--show-sdk-version"], deadline) or "").strip()
    sdk = version(sdk_text)
    if len(sdk) < 2:
        return fail(f"The selected Xcode reports no iOS Simulator SDK version ('{sdk_text}')")

    udid = device_runtime = None
    for _ in range(BOOT_ATTEMPTS):
        if udid is not None and deadline - time.monotonic() <= SETTLE_SECONDS:
            log(f"Out of time to boot {udid} again")
            break
        runtime, candidates = find_runtime(sdk, deadline)
        if candidates is None:
            return fail("xcrun simctl list runtimes did not answer")
        if runtime is None:
            found = "; ".join(f"{runtime['identifier']}: {describe(runtime)}" for runtime in candidates)
            return fail(f"No usable iOS {sdk_text} runtime for the selected Xcode's iOS {sdk_text} Simulator SDK"
                        + (f" ({found})" if found else ""))
        name = f"iOS {runtime['version']} ({runtime.get('buildversion', 'unknown build')})"
        # A device stays on the runtime it was created on.
        if runtime["identifier"] != device_runtime:
            device_type = next((device_type for device_type in runtime.get("supportedDeviceTypes", [])
                                if device_type.get("productFamily") == "iPhone"), None)
            if device_type is None:
                return fail(f"The {name} runtime supports no iPhone")
            udid = (capture(["xcrun", "simctl", "create", device_type["name"], device_type["identifier"],
                             runtime["identifier"]], deadline) or "").strip()
            if not udid:
                return fail(f"xcrun simctl create could not make a {device_type['name']} on {name}")
            device_runtime = runtime["identifier"]
            log(f"Created {device_type['name']} {udid} on {name} for the iOS {sdk_text} Simulator SDK")
        log(f"Booting {udid} on {name}")
        if boots(udid, runtime, deadline):
            print(udid)
            return 0
        show(["xcrun", "simctl", "shutdown", udid], deadline)
    return fail(f"{udid} did not stay booted")


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
