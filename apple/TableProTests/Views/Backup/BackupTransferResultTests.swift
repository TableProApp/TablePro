//
//  BackupTransferResultTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

@MainActor
struct BackupTransferResultTests {
    private func sheet(_ kind: BackupResultSheet.Kind, _ outcome: BackupResultSheet.Outcome) -> BackupResultSheet {
        BackupResultSheet(kind: kind, outcome: outcome, onClose: {}, onShowInFinder: nil)
    }

    private func batch(_ results: [NativeDumpBatchOutcome.Result]) -> BackupResultSheet.Outcome {
        let outcomes = results.enumerated().map { index, result in
            NativeDumpBatchOutcome(
                database: "db\(index)",
                destination: URL(fileURLWithPath: "/tmp/db\(index).sql"),
                result: result
            )
        }
        return .batch(outcomes: outcomes, directory: URL(fileURLWithPath: "/tmp", isDirectory: true))
    }

    @Test("A batch reads as one transfer verdict: every database, some, or none")
    func batchVerdict() {
        let all = sheet(.backup, batch([.succeeded(bytes: 10), .succeeded(bytes: 20)])).result
        #expect(all.outcome == .succeeded)
        #expect(all.title == String(localized: "Backup Complete"))

        let some = sheet(.backup, batch([.succeeded(bytes: 10), .failed(message: "denied")])).result
        #expect(some.outcome == .succeededWithIssues)
        #expect(some.title == String(localized: "Backup Finished With Problems"))

        let none = sheet(.backup, batch([.failed(message: "denied"), .cancelled])).result
        #expect(none.outcome == .failed)
    }

    @Test("A failed restore keeps the tool's message as the report and warns about a partial target")
    func failedRestore() {
        let result = sheet(.restore, .failure(message: "pg_restore: error", targetMayBeModified: true)).result
        #expect(result.outcome == .failed)
        #expect(result.returnsToForm)
        #expect(result.title == String(localized: "Restore Failed"))
        #expect(result.details?.copied == "pg_restore: error")
        #expect(result.message.contains(String(localized: "partial state")))
    }

    @Test("A restore that skipped settings says so under where it restored from")
    func restoreSkippedSettings() throws {
        let source = URL(fileURLWithPath: "/tmp/prod.dump")
        let result = sheet(.restore, .restoreSuccess(database: "prod", source: source, skippedSettings: ["transaction_timeout"]))
            .result
        let note = try #require(BackupResultSheet.skippedSettingsNote(["transaction_timeout"]))
        #expect(result.outcome == .succeeded)
        #expect(result.message.hasSuffix(note))
        #expect(result.message.contains(source.path))
    }

    @Test("A cancelled restore is stopped, not failed, and still warns about the target")
    func cancelledRestore() {
        let result = sheet(.restore, .cancelled).result
        #expect(result.outcome == .stopped)
        #expect(result.title == String(localized: "Restore Cancelled"))
        #expect(!result.message.isEmpty)
    }
}
