#!/usr/bin/env python3

import importlib.util
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "check_rust_process_launches", Path(__file__).with_name("check-rust-process-launches.py")
)
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

# The ssh launch as it shipped: a bare name, run from whatever PATH the app inherited.
RAW_COMMAND = """use std::process::Stdio;

use tokio::process::Command;

pub(crate) async fn run_control(ssh_program: &Path) -> io::Result<Output> {
    Command::new(ssh_program)
        .stdin(Stdio::null())
        .output()
        .await
}
"""

THROUGH_THE_BOUNDARY = """use tablepro_process::{Inherit, Program, ToolFamily, tokio_command};

pub(crate) async fn run_control() -> io::Result<Output> {
    let ssh = Program::find(&["ssh"], ToolFamily::Other)?;
    tokio_command(&ssh, Inherit::All).output().await
}
"""

NOT_A_LAUNCH = r'''use tiberius::{Command, CommandItem};

// Command::new would bypass the boundary.
/* std::process::Command::new("ssh") /* nested */ Command::new */
const NOTE: &str = "std::process::Command::new(\"ssh\")";
const RAW: &str = r#"Command::new("ssh") "quoted""#;
const QUOTE: char = '"';

fn sp_executesql<'a>(sql: &'a str) -> Command<'a> {
    let mut command = Command::new("sp_executesql");
    command.bind_param("@stmt", sql);
    let request = ExecCommand::new(["ls"]);
    command
}
'''

TEST_ONLY = """pub fn shipped() {}

#[cfg(test)]
mod tests {
    use std::process::Command;

    #[test]
    fn makes_a_fifo() {
        Command::new("mkfifo").status().unwrap();
    }
}

#[cfg(all(test, unix))]
fn helper() {
    std::process::Command::new("mkfifo");
}
"""

BYPASS_FORMS = [
    'std::process::Command::new("ssh");',
    'tokio::process::Command::new("ssh");',
    "let child = std :: process :: Command :: new(path);",
    "use std::process;\nfn f() { process::Command::new(path); }",
    "use std::process::{self as host};\nfn f() { host::Command::new(path); }",
    "use std::process::Command as Child;\nfn f() { Child::new(path); }",
    "use tokio::process::{Child, Command as Spawn};\nfn f() { Spawn::new(path); }",
    "use std::process::*;\nfn f() { Command::new(path); }",
    "use super::*;\nfn f() { Command::new(path); }",
    "fn f() { names.iter().map(Command::new); }",
    "use tiberius::Command;\nfn f() { std::process::Command::new(path); }",
    '#[cfg(target_os = "macos")]\nfn f() { Command::new(path); }',
    "#[cfg(not(test))]\nfn f() { Command::new(path); }",
    '#[cfg(any(test, feature = "fakes"))]\nfn f() { Command::new(path); }',
]


class CheckRustProcessLaunchesTests(unittest.TestCase):
    def scan(self, files):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            for relative, source in files.items():
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            return check.scan([root / "core", root / "linux"], root)

    def test_a_raw_command_fails(self):
        found = self.scan({"core/crates/ssh/src/supervisor.rs": RAW_COMMAND})
        self.assertEqual(
            found,
            ["core/crates/ssh/src/supervisor.rs:6: makes a process Command outside tablepro_process::command"],
        )

    def test_a_launch_through_the_boundary_passes(self):
        self.assertEqual(self.scan({"core/crates/ssh/src/supervisor.rs": THROUGH_THE_BOUNDARY}), [])

    def test_the_launcher_may_make_a_command(self):
        self.assertEqual(self.scan({check.LAUNCHER: RAW_COMMAND}), [])

    def test_comments_strings_and_other_command_types_pass(self):
        self.assertEqual(self.scan({"core/crates/drivers/mssql/src/write_batch.rs": NOT_A_LAUNCH}), [])

    def test_cfg_test_items_pass_and_shipped_code_beside_them_fails(self):
        source = TEST_ONLY + "\npub fn after() { std::process::Command::new(path); }\n"
        found = self.scan({"linux/crates/app/src/services/x.rs": source})
        self.assertEqual(
            found,
            ["linux/crates/app/src/services/x.rs:18: makes a process Command outside tablepro_process::command"],
        )

    def test_each_bypass_form_fails(self):
        for form in BYPASS_FORMS:
            with self.subTest(form=form):
                self.assertEqual(len(self.scan({"linux/crates/app/src/x.rs": form + "\n"})), 1)

    def test_a_test_module_file_and_its_children_pass(self):
        found = self.scan(
            {
                "core/crates/ssh/src/lib.rs": "mod session;\n#[cfg(test)]\nmod support;\n",
                "core/crates/ssh/src/session.rs": "#[cfg(test)]\n#[path = \"session_cases.rs\"]\nmod cases;\n",
                "core/crates/ssh/src/session_cases.rs": RAW_COMMAND,
                "core/crates/ssh/src/support/mod.rs": "mod fake;\n",
                "core/crates/ssh/src/support/fake.rs": RAW_COMMAND,
                "core/crates/ssh/src/session/live.rs": RAW_COMMAND,
            }
        )
        self.assertEqual(
            found,
            ["core/crates/ssh/src/session/live.rs:6: makes a process Command outside tablepro_process::command"],
        )

    def test_a_file_marked_test_only_passes(self):
        self.assertEqual(self.scan({"core/crates/net/src/x.rs": "#![cfg(test)]\n" + RAW_COMMAND}), [])

    def test_tests_and_test_crates_are_not_scanned(self):
        root = Path("/repo")
        self.assertFalse(check.is_scanned(root / "core/crates/ssh/tests/openssh_session.rs", root))
        self.assertFalse(check.is_scanned(root / "linux/crates/app/src/ui/editor/tests/mod.rs", root))
        self.assertFalse(check.is_scanned(root / "core/crates/test-fixtures/src/ssh_agent.rs", root))
        self.assertFalse(check.is_scanned(root / "core/crates/test-support/src/executable.rs", root))
        self.assertFalse(check.is_scanned(root / "linux/_build/target/debug/build/x/out/x.rs", root))
        self.assertTrue(check.is_scanned(root / "core/crates/ffi/src/command_line/mod.rs", root))


if __name__ == "__main__":
    unittest.main()
