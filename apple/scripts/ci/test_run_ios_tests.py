#!/usr/bin/env python3
"""Fixture tests for run-ios-tests.py."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SPEC = importlib.util.spec_from_file_location("run_ios_tests", Path(__file__).with_name("run-ios-tests.py"))
runner = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(runner)


class RunTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(directory.name)

    # Each run is (exit status, tests executed). Returns the exit status and the simulators the tests ran on.
    def run_main(self, runs: list[tuple[int, int]], replacement: str | None = "NEW") -> tuple[int, list[str]]:
        used: list[str] = []

        def run_tests(udid: str) -> int:
            used.append(udid)
            runner.RESULT.mkdir()
            return runs[len(used) - 1][0]

        with mock.patch.object(runner, "run_tests", run_tests), \
                mock.patch.object(runner, "executed_tests", lambda: runs[len(used) - 1][1]), \
                mock.patch.object(runner, "new_simulator", lambda old: replacement), \
                contextlib.redirect_stdout(io.StringIO()):
            return runner.main(["OLD"]), used

    def test_a_pass_runs_once(self) -> None:
        self.assertEqual(self.run_main([(0, 3200)]), (0, ["OLD"]))

    def test_a_failed_test_is_never_run_again(self) -> None:
        self.assertEqual(self.run_main([(65, 3200), (0, 3200)]), (65, ["OLD"]))

    def test_a_simulator_that_died_before_any_test_is_replaced_once(self) -> None:
        self.assertEqual(self.run_main([(65, 0), (0, 3200)]), (0, ["OLD", "NEW"]))
        self.assertTrue(runner.DIED.is_dir())
        self.assertTrue(runner.RESULT.is_dir())

    def test_a_second_death_fails(self) -> None:
        self.assertEqual(self.run_main([(65, 0), (70, 0)]), (70, ["OLD", "NEW"]))

    def test_no_new_simulator_keeps_the_failure(self) -> None:
        self.assertEqual(self.run_main([(65, 0)], replacement=None), (65, ["OLD"]))


if __name__ == "__main__":
    unittest.main()
