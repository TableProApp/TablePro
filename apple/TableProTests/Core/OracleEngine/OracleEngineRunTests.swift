import Foundation
import os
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
        let unit = CompiledUnit(schema: "App", name: "PKG_TAX", kind: "PACKAGE BODY")
        let report = report([
            .notice(severity: "ERROR", message: "3:7 PLS-00103: Encountered the symbol \"END\"", code: nil, unit: unit),
            .notice(severity: "ERROR", message: "4:1 PL/SQL: Statement ignored", code: nil, unit: unit),
            .finished(outcome: .completed(elapsedMs: 1), transaction: .idle),
        ])

        let error = #expect(throws: OracleEngineError.self) { try report.check(heldTransaction: false) }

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
            .notice(severity: "NOTICE", message: "one\n\ntwo", code: nil, unit: nil),
            .noticeLimitReached(retained: 1),
            .commandCompleted(rowsAffected: 3),
            .finished(outcome: .completed(elapsedMs: 1), transaction: .inTransaction),
        ])

        try report.check(heldTransaction: false)
        #expect(report.output == ["one", "", "two"])
        #expect(report.outputIsTruncated)
        #expect(report.rowsAffected == 3)
        #expect(report.transaction == .inTransaction)
    }

    @Test("A run that ended early throws why")
    func earlyEnds() {
        #expect(throws: CancellationError.self) {
            try report([.finished(outcome: .cancelled, transaction: .idle)]).check(heldTransaction: false)
        }
        #expect(throws: OracleEngineError(.queryTimedOut)) {
            try report([.finished(outcome: .timedOut(serverCancelled: true), transaction: .idle)]).check(heldTransaction: false)
        }
        #expect(throws: OracleEngineError(.queryTimedOutUnconfirmed)) {
            try report([.finished(outcome: .timedOut(serverCancelled: false), transaction: .unknown)])
                .check(heldTransaction: false)
        }
        #expect(throws: OracleEngineError(.connectionClosed)) {
            try report([]).check(heldTransaction: false)
        }
    }

    @Test("A read stops at its cap, and one with none at the emergency cap")
    func limits() {
        #expect(OracleRunLimits.capped(500).settings.rowLimit == 500)
        #expect(OracleRunLimits.capped(nil).settings.rowLimit == 5_000_000)
        #expect(OracleRunLimits.capped(0).settings.rowLimit == 5_000_000)
    }

    @Test("A stream takes every row, unless the reader names a number")
    func streamLimits() {
        #expect(OracleRunLimits.streaming(nil) == RunSettings(rowLimit: nil, timeoutMs: nil, byteLimit: nil))
        #expect(OracleRunLimits.streaming(501).rowLimit == 501)
    }

    @Test("SELECT 1 names a table where the server wants one, and any other statement goes as typed")
    func readableStatement() {
        let before23 = OracleServerRelease(major: 11, update: 2)
        #expect(OracleEngineDriver.readable(" select 1 ", on: before23) == "SELECT 1 FROM SYS.DUAL")
        #expect(OracleEngineDriver.readable("SELECT 1", on: nil) == "SELECT 1 FROM SYS.DUAL")
        #expect(OracleEngineDriver.readable("SELECT 1", on: OracleServerRelease(major: 23)) == "SELECT 1")
        #expect(OracleEngineDriver.readable("SELECT 1 FROM t", on: before23) == "SELECT 1 FROM t")
    }

    @Test("Only a run that ended by itself leaves a session to ask")
    func openSession() {
        #expect(report([.finished(outcome: .completed(elapsedMs: 1), transaction: .idle)]).leftSessionOpen)
        #expect(report([.finished(outcome: .timedOut(serverCancelled: true), transaction: .idle)]).leftSessionOpen)
        #expect(!report([.finished(outcome: .cancelled, transaction: .idle)]).leftSessionOpen)
        #expect(!report([]).leftSessionOpen)
    }

    @Test("A stream names its columns once, by the types the server settled on, also with no rows")
    func streamHeader() async throws {
        func columns(_ type: String) -> [ResultColumnInfo] {
            [ResultColumnInfo(name: "NOTE", typeName: type, valueKind: .text)]
        }
        let sent = OSAllocatedUnfairLock(initialState: [PluginStreamHeader]())
        var delivery = OracleRowDelivery(rowsPerBatch: 10) { element in
            if case .header(let header) = element { sent.withLock { $0.append(header) } }
        }

        try await delivery.deliver(.event(event: .resultSetStarted(setIndex: 0, columns: columns("LONG"))))
        #expect(sent.withLock { $0.isEmpty })
        try await delivery.deliver(.event(event: .columnsResolved(setIndex: 0, columns: columns("CLOB"))))
        try await delivery.deliver(.event(event: .resultSetFinished(
            setIndex: 0, rowCount: 0, totalRows: nil, truncation: .complete
        )))
        try await delivery.deliver(.event(event: .resultSetStarted(setIndex: 1, columns: columns("DATE"))))

        #expect(sent.withLock { $0.map(\.columnTypeNames) } == [["CLOB"]])
    }
}
