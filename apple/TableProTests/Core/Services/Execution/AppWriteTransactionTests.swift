//
//  AppWriteTransactionTests.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

private struct ConnectionDropped: LocalizedError {
    var errorDescription: String? { "Connection reset by peer" }
}

private struct Refused: LocalizedError {
    var errorDescription: String? { "The server refused it" }
}

// A session that answers as a server would and records every call the owner makes.
private final class FakeSession: Sendable {
    struct State {
        var calls: [String] = []
        var transactionState: PluginSessionTransactionState
        var commitError: (any Error)?
        var rollbackError: (any Error)?
        var stateAfterCommitError: PluginSessionTransactionState?
        var stateAfterRollbackError: PluginSessionTransactionState?
        var isPooled = true
        var closed = false
        var stopAfterBegin = false
    }

    let state: OSAllocatedUnfairLock<State>
    let stopped = OSAllocatedUnfairLock(initialState: false)
    let family: TransactionEngineFamily
    let readGate: AsyncGate?

    init(
        _ transactionState: PluginSessionTransactionState = .idle,
        family: TransactionEngineFamily = .postgres,
        readGate: AsyncGate? = nil,
        configure: (inout State) -> Void = { _ in }
    ) {
        var initial = State(transactionState: transactionState)
        configure(&initial)
        state = OSAllocatedUnfairLock(initialState: initial)
        self.family = family
        self.readGate = readGate
    }

    var calls: [String] { state.withLock { $0.calls } }
    var closed: Bool { state.withLock { $0.closed } }

    var channel: WriteTransactionChannel {
        WriteTransactionChannel(
            family: family,
            supportsTransactions: true,
            readState: { [self] in
                await readGate?.wait()
                // FreeTDS answers a cancelled read with nothing it can parse.
                if Task.isCancelled { return .unknown }
                return state.withLock { $0.transactionState }
            },
            begin: { [self] _ in
                state.withLock { $0.calls.append("BEGIN"); $0.transactionState = .inTransaction }
                if state.withLock({ $0.stopAfterBegin }) { stopped.withLock { $0 = true } }
            },
            commit: { [self] in
                try state.withLock { session in
                    session.calls.append("COMMIT")
                    if let error = session.commitError {
                        session.transactionState = session.stateAfterCommitError ?? session.transactionState
                        throw error
                    }
                    session.transactionState = .idle
                }
            },
            rollback: { [self] in
                try state.withLock { session in
                    session.calls.append("ROLLBACK")
                    if let error = session.rollbackError {
                        session.transactionState = session.stateAfterRollbackError ?? session.transactionState
                        throw error
                    }
                    session.transactionState = .idle
                }
            },
            hasLostConnection: { false },
            closeIfPooled: { [self] in
                state.withLock { session in
                    guard session.isPooled else { return false }
                    session.closed = true
                    return true
                }
            }
        )
    }

    func begin(wraps: Bool = true) async throws -> AppWriteTransaction {
        try await AppWriteTransaction.begin(
            on: channel, commitMode: .automatic, wraps: wraps, isStopped: { [stopped] in stopped.withLock { $0 } }
        )
    }
}

struct AppWriteTransactionTests {
    @Test("An idle session gets one BEGIN and one COMMIT, and the work is committed")
    func commitsItsOwn() async throws {
        let session = FakeSession()
        let transaction = try await session.begin()
        #expect(transaction.owner == .app)
        let ended = await transaction.commit()
        #expect(ended.outcome == .committed)
        #expect(session.calls == ["BEGIN", "COMMIT"])
    }

    @Test("A session holding the user's transaction is joined: no BEGIN, no COMMIT, and the work stays pending")
    func joinsTheUsersTransaction() async throws {
        let session = FakeSession(.inTransaction)
        let transaction = try await session.begin()
        #expect(transaction.owner == .session)
        let ended = await transaction.commit()
        #expect(ended.outcome == .stillOpen)
        #expect(ended.failure == nil)
        #expect(session.calls.isEmpty)
    }

    @Test("A Stop during the ownership probe still reads the session, so no BEGIN nests in the user's transaction")
    func stopDuringTheProbe() async throws {
        let gate = AsyncGate()
        let session = FakeSession(.inTransaction, readGate: gate)
        let task = Task { try await session.begin() }
        task.cancel()
        await gate.open()
        let transaction = try await task.value
        #expect(transaction.owner == .session)
        _ = await transaction.rollback()
        #expect(session.calls.isEmpty)
    }

    @Test("A Stop read right before COMMIT rolls back instead, and the ending says so")
    func stopBeforeCommit() async throws {
        let session = FakeSession()
        let transaction = try await session.begin()
        session.stopped.withLock { $0 = true }
        let ended = await transaction.commit()
        #expect(ended.outcome == .rolledBack)
        #expect(ended.wasStopped)
        #expect(session.calls == ["BEGIN", "ROLLBACK"])
        #expect(throws: CancellationError.self) { try ended.check() }
    }

    @Test("A Stop that lands during BEGIN rolls back and throws, so the work never starts")
    func stopDuringBegin() async throws {
        let session = FakeSession { $0.stopAfterBegin = true }
        await #expect(throws: CancellationError.self) { _ = try await session.begin() }
        #expect(session.calls == ["BEGIN", "ROLLBACK"])
    }

    @Test("A COMMIT whose reply is lost is unconfirmed, never committed, and its pooled connection is closed")
    func lostCommitReply() async throws {
        let session = FakeSession { $0.commitError = ConnectionDropped() }
        let transaction = try await session.begin()
        let ended = await transaction.commit()
        #expect(ended.outcome == .unconfirmed)
        #expect(ended.outcome.keepsWork == nil)
        #expect(session.closed)
        #expect(throws: WriteTransactionOutcomeError.self) { try ended.check() }
    }

    @Test("A refused COMMIT the server ended the transaction for is rolled back with no ROLLBACK sent")
    func refusedCommitTheServerEnded() async throws {
        let session = FakeSession {
            $0.commitError = Refused()
            $0.stateAfterCommitError = .idle
        }
        let transaction = try await session.begin()
        let ended = await transaction.commit()
        #expect(ended.outcome == .rolledBack)
        #expect(ended.failure is Refused)
        #expect(session.calls == ["BEGIN", "COMMIT"])
    }

    @Test("A refused COMMIT that keeps the transaction open is rolled back, so the lease does not inherit it")
    func refusedCommitStillOpen() async throws {
        let session = FakeSession(family: .sqlServer) { $0.commitError = Refused() }
        let transaction = try await session.begin()
        let ended = await transaction.commit()
        #expect(ended.outcome == .rolledBack)
        #expect(session.calls == ["BEGIN", "COMMIT", "ROLLBACK"])
    }

    @Test("A refused ROLLBACK on a pooled connection closes it, which rolls the transaction back")
    func refusedRollbackOnAPooledConnection() async throws {
        let session = FakeSession(family: .sqlServer) { $0.rollbackError = Refused() }
        let transaction = try await session.begin()
        let ended = await transaction.rollback()
        #expect(ended.outcome == .rolledBack)
        #expect(session.closed)
        #expect(!ended.leftOpen)
    }

    @Test("A refused ROLLBACK on the user's own session is reported still open, with the refusal")
    func refusedRollbackOnTheUsersSession() async throws {
        let session = FakeSession(family: .sqlServer) {
            $0.rollbackError = Refused()
            $0.isPooled = false
        }
        let transaction = try await session.begin()
        let ended = await transaction.rollback()
        #expect(ended.outcome == .stillOpen)
        #expect(ended.leftOpen)
        #expect(!session.closed)
        #expect(ended.error(after: Refused()) is WriteTransactionOutcomeError)
    }

    @Test("A PostgreSQL transaction a failed statement aborted is rolled back, since its COMMIT would keep nothing")
    func abortedTransactionRollsBack() async throws {
        let session = FakeSession()
        let transaction = try await session.begin()
        session.state.withLock { $0.transactionState = .abortedTransaction }
        let ended = await transaction.commit()
        #expect(ended.outcome == .rolledBack)
        #expect(session.calls == ["BEGIN", "ROLLBACK"])
    }

    @Test("Unwrapped work a Teradata ANSI session keeps pending is committed when the write settles")
    func teradataAnsiAdoptsTheImplicitTransaction() async throws {
        let session = FakeSession(family: .teradata)
        let transaction = try await session.begin(wraps: false)
        #expect(!transaction.isOpen)
        session.state.withLock { $0.transactionState = .inTransaction }
        let ended = await transaction.commit()
        #expect(ended.outcome == .committed)
        #expect(session.calls == ["COMMIT"])
    }

    @Test("Unwrapped Teradata ANSI work is kept on a Stop too, as an unwrapped run keeps what ran")
    func teradataAnsiStopKeepsUnwrappedWork() async throws {
        let session = FakeSession(family: .teradata)
        let transaction = try await session.begin(wraps: false)
        session.state.withLock { $0.transactionState = .inTransaction }
        session.stopped.withLock { $0 = true }
        let ended = await transaction.rollback()
        #expect(ended.outcome == .committed)
        #expect(session.calls == ["COMMIT"])
    }

    @Test("Unwrapped work on another engine settles as written, with nothing sent")
    func unwrappedWorkElsewhere() async throws {
        let session = FakeSession(family: .mysql)
        let transaction = try await session.begin(wraps: false)
        session.state.withLock { $0.transactionState = .inTransaction }
        let ended = await transaction.commit()
        #expect(ended.outcome == .committed)
        #expect(session.calls.isEmpty)
    }

    @Test("It settles once: a later COMMIT or ROLLBACK answers the first ending and sends nothing")
    func settlesOnce() async throws {
        let ends = OSAllocatedUnfairLock<[WriteTransactionOutcome]>(initialState: [])
        let session = FakeSession()
        let transaction = try await AppWriteTransaction.begin(
            on: session.channel, commitMode: .automatic, onEnd: { outcome in ends.withLock { $0.append(outcome) } }
        )
        _ = await transaction.commit()
        let again = await transaction.rollback()
        #expect(again.outcome == .committed)
        #expect(session.calls == ["BEGIN", "COMMIT"])
        #expect(ends.withLock { $0 } == [.committed])
    }

    @Test("A transaction the server ended is settled with nothing sent, and what it kept is unknown")
    func endedByServer() async throws {
        let session = FakeSession()
        let transaction = try await session.begin()
        let ended = transaction.endedByServer()
        #expect(ended.outcome == .unconfirmed)
        #expect(!transaction.isOpen)
        #expect(session.calls == ["BEGIN"])
    }
}
