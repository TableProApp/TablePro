#!/usr/bin/env python3
"""Fixture tests for boot-ios-simulator.py."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SPEC = importlib.util.spec_from_file_location("boot_ios_simulator", Path(__file__).with_name("boot-ios-simulator.py"))
boot = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(boot)

FAIL, HANG = "fail", "hang"
IPHONE_18_PRO = {"name": "iPhone 18 Pro", "productFamily": "iPhone",
                 "identifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro"}
IPHONE_DUO = {"name": "iPhone Duo", "productFamily": "iPhone",
              "identifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-Duo"}
IPAD = {"name": "iPad (A16)", "productFamily": "iPad", "identifier": "com.apple.CoreSimulator.SimDeviceType.iPad-A16"}
WATCH = {"name": "Apple Watch Ultra 4 (49mm)", "productFamily": "Apple Watch",
         "identifier": "com.apple.CoreSimulator.SimDeviceType.Apple-Watch-Ultra-4-49mm"}


class FakeSimulators:
    def __init__(self, root):
        self.root = root
        self.sdk = "27.1"
        self.sdk_fault = None
        self.runtimes = []
        self.devices = {}
        self.created = 0
        self.create_fault = None
        self.booted = set()
        self.on_boot = {}
        self.list_faults = {}
        self.on_scan = None
        self.now = 0.0
        self.calls = []

    def runtime(self, version, device_types, available=True, mounted=True, platform="iOS", build="24A94425"):
        identifier = f"com.apple.CoreSimulator.SimRuntime.{platform}-{version.replace('.', '-')}"
        bundle = self.root / f"{platform} {version} {build}.simruntime"
        if mounted:
            bundle.mkdir()
        entry = {
            "identifier": identifier, "version": version, "buildversion": build, "platform": platform,
            "isAvailable": available, "bundlePath": str(bundle), "supportedDeviceTypes": device_types,
        }
        if not available:
            entry["availabilityError"] = "runtime profile not found"
        self.runtimes.append(entry)
        return entry

    # One entry per boot, in order: FAIL, HANG, or a callable run once the device booted.
    def boot_effects(self, *effects):
        self.on_boot = list(effects)

    # One entry per list of that kind, in order: FAIL, HANG, "garbage", or None for a good answer.
    def list_effects(self, kind, *effects):
        self.list_faults[kind] = list(effects)

    def __call__(self, arguments, **options):
        self.calls.append((arguments, options.get("stdout") is sys.stderr, options.get("timeout")))
        if options.get("timeout") is None:
            raise AssertionError(f"{arguments} has no timeout and could block the step")
        if arguments == ["xcrun", "--sdk", "iphonesimulator", "--show-sdk-version"]:
            if self.sdk_fault == HANG:
                self.hang(arguments, options["timeout"])
            if self.sdk_fault == FAIL:
                return subprocess.CompletedProcess(arguments, 1, "", "SDK \"iphonesimulator\" cannot be located")
            return subprocess.CompletedProcess(arguments, 0, f"{self.sdk}\n", "")
        if arguments[:4] == ["xcrun", "simctl", "list", "-j"]:
            faults = self.list_faults.get(arguments[4], [])
            fault = faults.pop(0) if len(faults) > 1 else (faults[0] if faults else None)
            if fault == HANG:
                self.hang(arguments, options["timeout"])
            if fault == FAIL:
                return subprocess.CompletedProcess(arguments, 1, "", "CoreSimulatorService connection became invalid")
            text = "Unable to locate device set" if fault == "garbage" else json.dumps(self.listing(arguments[4]))
            return subprocess.CompletedProcess(arguments, 0, text, "")
        if arguments[:3] == ["xcrun", "simctl", "create"]:
            if self.create_fault == FAIL:
                return subprocess.CompletedProcess(arguments, 1, "", "Invalid device type")
            self.created += 1
            udid = f"UDID-{self.created}"
            self.devices.setdefault(arguments[5], []).append({"udid": udid, "name": arguments[3],
                                                             "deviceTypeIdentifier": arguments[4]})
            return subprocess.CompletedProcess(arguments, 0, f"{udid}\n", "")
        if arguments[:3] == ["xcrun", "simctl", "bootstatus"]:
            effect = self.on_boot.pop(0) if self.on_boot else None
            if effect == HANG:
                self.hang(arguments, options["timeout"])
            if effect == FAIL:
                return subprocess.CompletedProcess(arguments, 1)
            self.booted.add(arguments[3])
            if effect is not None:
                effect()
            return subprocess.CompletedProcess(arguments, 0)
        if arguments == ["xcrun", "simctl", "runtime", "scan-and-mount"] and self.on_scan is not None:
            self.on_scan()
        if arguments[:3] == ["xcrun", "simctl", "shutdown"]:
            self.booted.discard(arguments[3])
        return subprocess.CompletedProcess(arguments, 0)

    def hang(self, arguments, timeout):
        self.now += timeout
        raise subprocess.TimeoutExpired(arguments, timeout)

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds

    def listing(self, kind):
        if kind == "runtimes":
            return {"runtimes": self.runtimes}
        return {"devices": {
            runtime: [{**device, "isAvailable": True, "state": "Booted" if device["udid"] in self.booted else "Shutdown"}
                      for device in entries]
            for runtime, entries in self.devices.items()
        }}

    def commands(self):
        return [arguments for arguments, _, _ in self.calls]

    def creates(self):
        return [arguments[3:] for arguments in self.commands() if arguments[:3] == ["xcrun", "simctl", "create"]]

    def boots(self):
        return [arguments[3] for arguments in self.commands() if arguments[:3] == ["xcrun", "simctl", "bootstatus"]]


class BootIOSSimulatorTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        self.sims = FakeSimulators(self.root)

    def run_script(self, arguments=()):
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(boot.subprocess, "run", self.sims), \
                mock.patch.object(boot.time, "sleep", self.sims.sleep), \
                mock.patch.object(boot.time, "monotonic", self.sims.monotonic), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = boot.main(list(arguments))
        return status, out.getvalue().strip(), err.getvalue()

    def assert_fails(self, message):
        status, udid, err = self.run_script()
        self.assertEqual((status, udid), (1, ""))
        self.assertIn(f"::error::{message}", err)
        self.assertEqual(self.sims.commands()[-1], ["xcrun", "simctl", "list", "runtimes"])
        return err

    def xcode_27_image(self):
        self.sims.runtime("27.0", [IPHONE_18_PRO, IPAD], build="24A434")
        sdk_runtime = self.sims.runtime("27.1", [IPHONE_DUO])
        self.sims.runtime("27.2", [IPHONE_18_PRO, IPAD], build="24B8117")
        self.sims.runtime("27.2", [WATCH], platform="watchOS", build="24R500")
        return sdk_runtime

    def test_boots_the_first_iphone_of_the_runtime_that_matches_the_sdk(self):
        runtime = self.xcode_27_image()
        status, udid, err = self.run_script()
        self.assertEqual((status, udid), (0, "UDID-1"))
        self.assertEqual(self.sims.creates(), [["iPhone Duo", IPHONE_DUO["identifier"], runtime["identifier"]]])
        self.assertEqual(self.sims.booted, {"UDID-1"})
        self.assertIn("Created iPhone Duo UDID-1 on iOS 27.1 (24A94425) for the iOS 27.1 Simulator SDK", err)
        self.assertIn(["xcrun", "simctl", "runtime", "list"], self.sims.commands())

    def test_takes_the_first_iphone_the_runtime_lists_and_no_other_family(self):
        self.sims.runtime("27.1", [IPAD, IPHONE_18_PRO, IPHONE_DUO])
        self.assertEqual(self.run_script()[0], 0)
        self.assertEqual(self.sims.creates()[0][0], "iPhone 18 Pro")

    def test_a_runtime_of_the_sdk_with_a_patch_version_matches_and_the_newest_wins(self):
        self.sims.runtime("27.1", [IPHONE_18_PRO], build="24A94232")
        self.sims.runtime("27.1.1", [IPHONE_DUO])
        self.sims.runtime("27.10", [IPHONE_18_PRO], build="24C100")
        self.assertEqual(self.run_script()[0], 0)
        self.assertEqual(self.sims.creates()[0][2], "com.apple.CoreSimulator.SimRuntime.iOS-27-1-1")

    def test_fails_when_no_runtime_matches_the_sdk_and_boots_no_other(self):
        self.sims.runtime("27.0", [IPHONE_18_PRO])
        self.sims.runtime("27.2", [IPHONE_18_PRO])
        self.assert_fails("No usable iOS 27.1 runtime for the selected Xcode's iOS 27.1 Simulator SDK.")
        self.assertEqual((self.sims.creates(), self.sims.boots()), ([], []))

    def test_fails_naming_a_matching_runtime_that_is_unavailable_or_unmounted(self):
        self.sims.runtime("27.1", [IPHONE_DUO], available=False)
        self.sims.runtime("27.1.1", [IPHONE_DUO], mounted=False)
        self.sims.runtime("27.2", [IPHONE_18_PRO])
        err = self.assert_fails("No usable iOS 27.1 runtime")
        self.assertIn("iOS-27-1: runtime profile not found", err)
        self.assertIn("iOS-27-1-1: bundle not mounted at", err)
        self.assertEqual(self.sims.boots(), [])

    def test_fails_when_the_runtime_supports_no_iphone(self):
        self.sims.runtime("27.1", [IPAD])
        self.assert_fails("The iOS 27.1 (24A94425) runtime supports no iPhone")
        self.assertEqual(self.sims.creates(), [])

    def test_fails_when_xcode_reports_no_simulator_sdk(self):
        self.xcode_27_image()
        for fault in [FAIL, HANG]:
            with self.subTest(fault=fault):
                self.sims.sdk_fault = fault
                self.assert_fails("The selected Xcode reports no iOS Simulator SDK version")
                self.assertEqual(self.sims.creates(), [])

    def test_fails_when_the_device_cannot_be_created(self):
        self.xcode_27_image()
        self.sims.create_fault = FAIL
        self.assert_fails("xcrun simctl create could not make a iPhone Duo on iOS 27.1 (24A94425)")
        self.assertEqual(self.sims.boots(), [])

    # Every iOS job from 2026-11-27 to 11-28 failed here: a list over 30 s after the boot was taken as a lost runtime.
    def test_waits_for_a_list_that_does_not_answer_after_the_boot(self):
        self.xcode_27_image()
        self.sims.list_effects("devices", HANG, HANG, FAIL, None)
        status, udid, err = self.run_script()
        self.assertEqual((status, udid), (0, "UDID-1"))
        self.assertEqual(self.sims.boots(), ["UDID-1"])
        self.assertIn("did not answer in time", err)
        self.assertNotIn("shutdown", " ".join(" ".join(command) for command in self.sims.commands()))

    def test_waits_for_a_runtime_list_that_does_not_answer_at_first(self):
        self.xcode_27_image()
        self.sims.list_effects("runtimes", HANG, "garbage", None)
        status, udid, err = self.run_script()
        self.assertEqual((status, udid), (0, "UDID-1"))
        self.assertIn("printed no JSON", err)

    def test_boots_the_same_device_again_when_it_shut_down_after_the_boot(self):
        self.xcode_27_image()
        self.sims.boot_effects(lambda: self.sims.booted.discard("UDID-1"))
        status, udid, err = self.run_script()
        self.assertEqual((status, udid), (0, "UDID-1"))
        self.assertEqual(self.sims.boots(), ["UDID-1", "UDID-1"])
        self.assertEqual(len(self.sims.creates()), 1)
        self.assertIn("UDID-1 is Shutdown 60 s after its boot", err)

    def test_boots_again_on_the_runtime_mounted_again_after_an_unmount(self):
        runtime = self.xcode_27_image()

        def unmount_and_remount():
            Path(runtime["bundlePath"]).rmdir()
            runtime["bundlePath"] = str(self.root / "remounted.simruntime")
            Path(runtime["bundlePath"]).mkdir()

        self.sims.boot_effects(unmount_and_remount)
        status, udid, err = self.run_script()
        self.assertEqual((status, udid), (0, "UDID-1"))
        self.assertEqual(self.sims.boots(), ["UDID-1", "UDID-1"])
        self.assertIn("UDID-1 booted, then its runtime was unmounted", err)

    def test_mounts_the_runtime_again_when_none_of_the_sdk_is_listed(self):
        runtime = self.xcode_27_image()
        self.sims.runtimes.remove(runtime)
        self.sims.on_scan = lambda: self.sims.runtimes.append(runtime)
        self.assertEqual(self.run_script()[:2], (0, "UDID-1"))
        self.assertEqual(self.sims.creates()[0][2], runtime["identifier"])

    def test_asks_once_to_mount_a_runtime_that_stays_away_and_ends_within_the_budget(self):
        self.sims.runtimes.remove(self.xcode_27_image())
        self.assert_fails("No usable iOS 27.1 runtime")
        self.assertEqual(self.sims.commands().count(["xcrun", "simctl", "runtime", "scan-and-mount"]), 1)
        self.assertLessEqual(self.sims.now, boot.BUDGET + boot.SIMCTL_TIMEOUT)

    def test_creates_a_device_on_the_other_sdk_runtime_when_the_chosen_one_unmounts(self):
        self.sims.runtime("27.1", [IPHONE_DUO])
        newest = self.sims.runtime("27.1.1", [IPHONE_DUO], build="24A95000")
        self.sims.boot_effects(lambda: Path(newest["bundlePath"]).rmdir())
        status, udid, _ = self.run_script()
        self.assertEqual((status, udid), (0, "UDID-2"))
        self.assertEqual([create[2] for create in self.sims.creates()],
                         [newest["identifier"], "com.apple.CoreSimulator.SimRuntime.iOS-27-1"])
        self.assertEqual(self.sims.boots(), ["UDID-1", "UDID-2"])

    def test_fails_when_the_runtime_is_gone_after_the_boot(self):
        runtime = self.xcode_27_image()
        self.sims.boot_effects(lambda: Path(runtime["bundlePath"]).rmdir())
        err = self.assert_fails("No usable iOS 27.1 runtime")
        self.assertIn("UDID-1 booted, then its runtime was unmounted", err)
        self.assertEqual(self.sims.boots(), ["UDID-1"])

    def test_fails_after_every_boot_fails_or_hangs(self):
        self.xcode_27_image()
        self.sims.boot_effects(FAIL, HANG)
        err = self.assert_fails("UDID-1 did not stay booted")
        self.assertEqual(self.sims.boots(), ["UDID-1", "UDID-1"])
        self.assertEqual(err.count("UDID-1 did not boot"), 2)

    def test_fails_when_simctl_never_answers_after_the_boot(self):
        self.xcode_27_image()
        self.sims.list_effects("devices", HANG)
        err = self.assert_fails("UDID-1 did not stay booted")
        self.assertIn("CoreSimulatorService stopped answering after UDID-1 booted", err)
        self.assertLessEqual(self.sims.now, boot.BUDGET + boot.SIMCTL_TIMEOUT)

    def test_fails_when_simctl_cannot_list_the_runtimes(self):
        for fault in [FAIL, HANG, "garbage"]:
            with self.subTest(fault=fault):
                self.sims.now = 0.0
                self.sims.list_effects("runtimes", fault)
                self.assert_fails("xcrun simctl list runtimes did not answer")
                self.assertLessEqual(self.sims.now, boot.BUDGET + boot.SIMCTL_TIMEOUT)
                self.assertEqual(self.sims.boots(), [])

    def test_ends_in_the_error_within_the_budget_when_boots_hang(self):
        self.xcode_27_image()
        self.sims.boot_effects(HANG, HANG)
        self.assert_fails("UDID-1 did not stay booted")
        # The last boot's timeout keeps the settle window inside the budget.
        self.assertLessEqual(self.sims.now, boot.BUDGET + boot.SIMCTL_TIMEOUT)

    def test_keeps_child_output_off_stdout(self):
        self.xcode_27_image()
        self.sims.boot_effects(FAIL, FAIL)
        self.assertEqual(self.run_script()[0], 1)
        for arguments, to_stderr, _ in self.sims.calls:
            if arguments[:3] in (["xcrun", "simctl", "bootstatus"], ["xcrun", "simctl", "shutdown"]) \
                    or arguments[2:4] == ["list", "runtimes"] or arguments[2:4] == ["runtime", "list"]:
                with self.subTest(arguments=arguments):
                    self.assertTrue(to_stderr)

    def test_takes_no_arguments(self):
        status, _, err = self.run_script(["iPhone 18 Pro"])
        self.assertEqual(status, 2)
        self.assertIn("Usage:", err)
        self.assertEqual(self.sims.calls, [])


if __name__ == "__main__":
    unittest.main()
