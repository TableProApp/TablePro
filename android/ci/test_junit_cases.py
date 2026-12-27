#!/usr/bin/env python3
"""Tests junit-cases.py. The reports keep the shape Gradle 9.8 and the Android plugin 9.4 write."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("junit-cases.py")

PASSING = """<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="app.tablepro.model.TabsTest" tests="2" skipped="0" failures="0" errors="0">
  <properties/>
  <testcase name="opens a tab" classname="app.tablepro.model.TabsTest" time="0.01"/>
  <testcase name="closes a tab" classname="app.tablepro.model.TabsTest" time="0.01"/>
</testsuite>
"""
MIXED = """<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="app.tablepro.interop.CoreTest" tests="3" skipped="1" failures="1" errors="0">
    <testcase name="opens" classname="app.tablepro.interop.CoreTest"/>
    <testcase name="reads" classname="app.tablepro.interop.CoreTest"><failure message="no">trace</failure></testcase>
    <testcase name="waits" classname="app.tablepro.interop.CoreTest"><skipped/></testcase>
  </testsuite>
</testsuites>
"""
SKIPPED = '<testsuite><testcase name="waits" classname="a.B"><skipped/></testcase></testsuite>'


class JUnitCasesTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)

    def write(self, name, text, modified=2_000):
        path = self.folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        os.utime(path, (modified, modified))
        return path

    def run_script(self, *arguments):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), *map(str, arguments)], capture_output=True, text=True, check=False)
        return result.returncode, result.stdout

    def test_every_report_under_the_folders_is_counted(self):
        self.write("model/TEST-a.xml", PASSING)
        self.write("interop/nested/TEST-b.xml", PASSING)
        code, out = self.run_script(self.folder / "model", self.folder / "interop")
        self.assertEqual(code, 0)
        self.assertIn("cases: 4 executed, 4 passed, 0 failed, 0 skipped", out)

    def test_a_failure_is_named_and_a_skipped_case_is_not_counted_as_run(self):
        self.write("TEST-a.xml", MIXED)
        code, out = self.run_script(self.folder)
        self.assertEqual(code, 1)
        self.assertIn("cases: 2 executed, 1 passed, 1 failed, 1 skipped", out)
        self.assertIn("  app.tablepro.interop.CoreTest.reads\n", out)

    def test_no_case_is_not_a_pass(self):
        self.assertEqual(self.run_script(self.folder)[0], 2)
        self.assertEqual(self.run_script(self.folder / "missing")[0], 2)
        self.write("TEST-a.xml", SKIPPED)
        self.assertEqual(self.run_script(self.folder)[0], 2)

    def test_the_reports_of_an_earlier_run_do_not_count(self):
        started = self.write("started", "", modified=1_000)
        self.write("old/TEST-a.xml", MIXED, modified=500)
        code, out = self.run_script("--newer-than", started, self.folder)
        self.assertEqual(code, 2)
        self.assertIn("cases: 0 executed", out)
        self.assertIn("left out: 1 reports of an earlier run", out)
        self.write("new/TEST-b.xml", PASSING, modified=1_500)
        self.assertEqual(self.run_script("--newer-than", started, self.folder)[0], 0)

    def test_a_report_cut_short_is_not_a_pass(self):
        self.write("TEST-a.xml", PASSING)
        self.write("TEST-b.xml", PASSING[:120])
        code, out = self.run_script(self.folder)
        self.assertEqual(code, 2)
        self.assertIn("unreadable: ", out)


if __name__ == "__main__":
    unittest.main()
