import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

struct OracleEngineRunTests {
    private func report(_ events: [RunEvent]) -> OracleRunReport {
        var report = OracleRunReport()
        events.forEach { report.apply($0) }
        return report
    }

    @Test("A unit stored with compile errors fails, names itself and says it ran")
    func compileError() {
        let sql = "create or replace editionable package body \"App\".pkg_tax is begin null; end;"
        let report = report([
            .notice(severity: "ERROR", message: "3:7 PLS-00103: Encountered the symbol \"END\"", code: nil),
            .notice(severity: "ERROR", message: "4:1 PL/SQL: Statement ignored", code: nil),
            .finished(outcome: .completed(elapsedMs: 1), transaction: .idle),
        ])

        let error = #expect(throws: OracleEngineError.self) { try report.check(sql: sql, heldTransaction: false) }

        #expect(error?.statementRanOnServer == true)
        #expect(error?.pluginErrorMessage == """
            PACKAGE BODY PKG_TAX was created with compilation errors:
            Line 3, column 7: PLS-00103: Encountered the symbol "END"
            Line 4, column 1: PL/SQL: Statement ignored
            """)
    }

    @Test("What the server printed is kept line by line, apart from errors")
    func serverOutput() throws {
        let report = report([
            .notice(severity: "NOTICE", message: "one\n\ntwo", code: nil),
            .noticeLimitReached(retained: 1),
            .commandCompleted(rowsAffected: 3),
            .finished(outcome: .completed(elapsedMs: 1), transaction: .inTransaction),
        ])

        try report.check(sql: "BEGIN NULL; END;", heldTransaction: false)
        #expect(report.output == ["one", "", "two"])
        #expect(report.outputIsTruncated)
        #expect(report.rowsAffected == 3)
        #expect(report.transaction == .inTransaction)
    }

    @Test("A run that ended early throws why")
    func earlyEnds() {
        #expect(throws: CancellationError.self) {
            try report([.finished(outcome: .cancelled, transaction: .idle)]).check(sql: "", heldTransaction: false)
        }
        #expect(throws: OracleEngineError(.queryTimedOut)) {
            try report([.finished(outcome: .timedOut(serverCancelled: true), transaction: .idle)]).check(sql: "", heldTransaction: false)
        }
        #expect(throws: OracleEngineError(.connectionClosed)) {
            try report([]).check(sql: "", heldTransaction: false)
        }
    }

    @Test("A read stops at its cap, and one with none at the emergency cap")
    func limits() {
        #expect(OracleRunLimits.capped(500).settings.rowLimit == 500)
        #expect(OracleRunLimits.capped(nil).settings.rowLimit == 5_000_000)
        #expect(OracleRunLimits.capped(0).settings.rowLimit == 5_000_000)
    }

    @Test("The unit a CREATE names is read past comments, modifiers and its owner", arguments: [
        ("CREATE PROCEDURE p AS BEGIN NULL; END;", "PROCEDURE", "P"),
        ("/* x */ create -- y\n or replace function hr . \"Total\"\"s\" return number", "FUNCTION", "Total\"s"),
        ("CREATE TRIGGER IF NOT EXISTS hr.audit_t BEFORE INSERT", "TRIGGER", "AUDIT_T"),
        ("CREATE OR REPLACE NONEDITIONABLE TYPE BODY t_addr AS", "TYPE BODY", "T_ADDR"),
    ])
    func unitHeader(sql: String, type: String, name: String) {
        #expect(OraclePLSQLUnit.definition(in: sql) == OraclePLSQLUnit(type: type, name: name))
    }

    @Test("A statement that stores no unit names none", arguments: ["CREATE TABLE t (a NUMBER)", "SELECT 1 FROM dual", ""])
    func noUnit(sql: String) {
        #expect(OraclePLSQLUnit.definition(in: sql) == nil)
    }
}
