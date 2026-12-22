//
//  ImportSinkCommitOutcomeTests.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

private struct Dropped: LocalizedError {
    var errorDescription: String? { "Connection reset by peer" }
}

// A session whose state follows BEGIN, COMMIT and ROLLBACK, and whose state read can be held open.
private final class OutcomeDriver: PluginDriverStub, @unchecked Sendable {
    struct Knobs {
        var state = PluginSessionTransactionState.idle
        var calls: [String] = []
        var commitError: (any Error)?
        var rollbackError: (any Error)?
        var holdStateRead: Int?
        var stateReads = 0
    }

    let knobs = OSAllocatedUnfairLock(initialState: Knobs())
    let readGate = AsyncGate()

    var calls: [String] { knobs.withLock { $0.calls } }
    var supportsTransactions: Bool { true }
    var supportsTransactionalDDL: Bool { true }

    func execute(query: String) async throws -> PluginQueryResult {
        knobs.withLock { $0.calls.append(query) }
        return .empty
    }

    func sessionTransactionState() async -> PluginSessionTransactionState {
        let holds = knobs.withLock { knobs -> Bool in
            knobs.stateReads += 1
            return knobs.holdStateRead == knobs.stateReads
        }
        if holds { await readGate.wait() }
        return knobs.withLock { $0.state }
    }

    func beginTransaction(mode: PluginTransactionAccessMode) async throws {
        knobs.withLock { $0.calls.append("BEGIN"); $0.state = .inTransaction }
    }

    func commitTransaction() async throws {
        try knobs.withLock { knobs in
            knobs.calls.append("COMMIT")
            if let error = knobs.commitError {
                knobs.state = .unknown
                throw error
            }
            knobs.state = .idle
        }
    }

    func rollbackTransaction() async throws {
        try knobs.withLock { knobs in
            knobs.calls.append("ROLLBACK")
            if let error = knobs.rollbackError { throw error }
            knobs.state = .idle
        }
    }
}

struct ImportSinkCommitOutcomeTests {
    private func owner(on driver: OutcomeDriver, run: ImportRun) async throws -> ImportDataSinkAdapter {
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mssql), pluginDriver: driver)
        let sink = ImportDataSinkAdapter(driver: adapter, databaseType: .mssql, importRun: run, fileIndex: nil)
        try await sink.prepareImportRun()
        try await sink.beginTransaction()
        return sink
    }

    @Test("A Stop during the probe before COMMIT holds the COMMIT for the answer, and Roll Back sends no COMMIT")
    func stopDuringTheFinalProbe() async throws {
        let driver = OutcomeDriver()
        let run = ImportRun()
        let sink = try await owner(on: driver, run: run)
        driver.knobs.withLock { $0.holdStateRead = $0.stateReads + 1 }

        let commit = Task { try await sink.commitTransaction() }
        try await waitUntil { driver.knobs.withLock { $0.stateReads } == driver.knobs.withLock { $0.holdStateRead } }
        run.requestPause()
        await driver.readGate.open()
        try await waitUntil { run.questionIfPaused() != nil }
        let generation = try #require(run.questionIfPaused()?.generation)
        run.stop(.rollBack, generation: generation)

        await #expect(throws: PluginImportCancellationError.self) { try await commit.value }
        try await sink.rollbackTransaction()
        #expect(driver.calls == ["BEGIN", "ROLLBACK"])
        #expect(sink.transactionOutcome == .rolledBack)
    }

    @Test("A Stop during the probe that the user answers with Keep commits once the answer comes")
    func stopDuringTheFinalProbeThenKeep() async throws {
        let driver = OutcomeDriver()
        let run = ImportRun()
        let sink = try await owner(on: driver, run: run)
        driver.knobs.withLock { $0.holdStateRead = $0.stateReads + 1 }

        let commit = Task { try await sink.commitTransaction() }
        try await waitUntil { driver.knobs.withLock { $0.stateReads } == driver.knobs.withLock { $0.holdStateRead } }
        run.requestPause()
        await driver.readGate.open()
        try await waitUntil { run.questionIfPaused() != nil }
        #expect(!driver.calls.contains("COMMIT"))
        let generation = try #require(run.questionIfPaused()?.generation)
        run.stop(.commit, generation: generation)

        try await commit.value
        #expect(driver.calls == ["BEGIN", "COMMIT"])
        #expect(sink.transactionOutcome == .committed)
    }

    @Test("A COMMIT and a ROLLBACK both lost leave the import unconfirmed, so no file is recorded as imported")
    func lostCommitAndRollback() async throws {
        let driver = OutcomeDriver()
        let run = ImportRun()
        let sink = try await owner(on: driver, run: run)
        driver.knobs.withLock {
            $0.commitError = Dropped()
            $0.rollbackError = Dropped()
        }

        await #expect(throws: WriteTransactionOutcomeError.self) { try await sink.commitTransaction() }
        try await sink.rollbackTransaction()

        #expect(sink.transactionOutcome == .unconfirmed)
        #expect(!RowImportBatchReport(
            files: [], outcomes: [], ending: .completed, transaction: sink.transactionOutcome, executionTime: 0
        ).rowsKept)
    }
}
