#!/usr/bin/env python3
"""Fixture tests for check-duckdb-qualified-calls.py."""

import contextlib
import importlib.util
import io
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "check_duckdb_qualified_calls", Path(__file__).with_name("check-duckdb-qualified-calls.py")
)
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

# The connect-time reads as they shipped before the fix.
REPORTED_SWIFT = '''enum Queries {
    static let currentPosition = """
        SELECT name, value
        FROM duckdb_settings()
        WHERE name IN ('search_path', 'schema')
        """
    static let transactionIdQuery = "SELECT txid_current()::VARCHAR"
    static func probe(_ target: String) -> String {
        "SELECT COUNT(*) FROM (SELECT 1 FROM \\(target) LIMIT 1) AS _t"
    }
    static let lockdown = "SET allowed_directories = ['/tmp']"
}
'''

QUALIFIED_SWIFT = '''enum Queries {
    static let currentPosition = """
        SELECT name, value, CAST(value AS VARCHAR), COALESCE(value, '')
        FROM system.main.duckdb_settings()
        WHERE name IN ('search_path', 'schema') AND NOT EXISTS (SELECT 1)
        """
    static let keys = "SELECT system.main.unnest(c) AS k FROM system.main.duckdb_constraints() AS d(c)"
    static func probe(_ target: String) -> String {
        "SELECT system.main.count_star() FROM \\(target) WHERE x::DECIMAL(18, 3) > 0"
    }
    static let lockdown = "SET allowed_directories = system.main.list_value('/tmp')"
    static let createTable = "CREATE TABLE \\"t\\" (a INTEGER, PRIMARY KEY (a))"
}
'''

NOT_SQL_SWIFT = '''// SELECT count(*) in a comment.
enum Words {
    static var message: String {
        String(localized: "Ask for count(*) on the table.")
    }
    func log() {
        logger.warning("Left out invalid index(es) on the table")
    }
    static let bracket = "["
    static let host = "[\\(host)]"
    static let template = """
        -- now() in a SQL comment
        SELECT 'count(x) in a literal'
        """
}
'''

REPORTED_RUST = '''pub(crate) fn open() {
    let catalog = root.query_row("SELECT current_database()", [], |row| row.get(0));
    let sql = "SELECT schema_name FROM duckdb_schemas() \\
               WHERE database_name = ? ORDER BY schema_name";
    let raw = r#"SELECT version()"#;
    let formatted = format!("SELECT count(*) FROM {table} WHERE x IN [1, 2]");
}
'''

QUALIFIED_RUST = '''pub(crate) fn open() {
    let catalog = root.query_row("SELECT system.main.current_database()", [], |row| row.get(0));
    let sql = "SELECT schema_name FROM system.main.duckdb_schemas() \\
               WHERE database_name = ? ORDER BY schema_name";
    let raw = r#"SELECT system.main.version() AS "v""#;
    let formatted = format!("SELECT system.main.count_star() FROM {table} WHERE {{x}} = 1");
    let typed = "SELECT CAST(expressions AS VARCHAR[]) FROM system.main.duckdb_indexes()";
    let byte = b'(';
    let ch = '[';
    tracing::warn!("could not read the databases() an open file has attached");
    let failure = result.expect("count(*) failed");
}

#[cfg(test)]
mod tests {
    fn fixture() {
        let _ = "CREATE MACRO count_star() AS 4242";
    }
}
'''


class CheckTests(unittest.TestCase):
    def violations(self, source, name):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / name
            path.write_text(source, encoding="utf-8")
            return check.violations(path)

    def test_reported_swift_reads_are_flagged(self):
        names = [name for _, name in self.violations(REPORTED_SWIFT, "Queries.swift")]
        self.assertEqual(names, ["duckdb_settings", "txid_current", "COUNT", "["])

    def test_qualified_swift_passes(self):
        self.assertEqual(self.violations(QUALIFIED_SWIFT, "Queries.swift"), [])

    def test_text_that_is_not_sql_passes(self):
        self.assertEqual(self.violations(NOT_SQL_SWIFT, "Words.swift"), [])

    def test_reported_rust_reads_are_flagged(self):
        names = sorted(name for _, name in self.violations(REPORTED_RUST, "instance.rs"))
        self.assertEqual(names, ["[", "count", "current_database", "duckdb_schemas", "version"])

    def test_qualified_rust_and_its_tests_pass(self):
        self.assertEqual(self.violations(QUALIFIED_RUST, "instance.rs"), [])

    def test_a_stored_default_is_exempt_only_where_listed(self):
        source = 'func f() -> String { "nextval(\'s\')" }\n'
        self.assertEqual(self.violations(source, "DuckDBSchemaQueries.swift"), [])
        self.assertEqual([name for _, name in self.violations(source, "Other.swift")], ["nextval"])

    def test_main_reports_each_violation_and_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "Queries.swift"
            path.write_text(REPORTED_SWIFT, encoding="utf-8")
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                status = check.main([str(path)])
        self.assertEqual(status, 1)
        self.assertIn("duckdb_settings(...) names no catalog; call it as system.main.duckdb_settings", output.getvalue())

    def test_the_drivers_pass(self):
        with contextlib.redirect_stdout(io.StringIO()) as output:
            status = check.main([])
        self.assertEqual(status, 0, output.getvalue())


if __name__ == "__main__":
    unittest.main()
