//
//  AppWriteTransaction.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

// What became of the work an app-owned write ran. A write path takes its history, counts and status from this, never
// from the statements it ran.
internal enum WriteTransactionOutcome: Equatable, Sendable {
    // On the server: committed, or written as it ran where nothing wrapped it.
    case committed
    case rolledBack
    // Pending in a transaction the app did not end: the user's, Manual Commit's hold, or one a refused ROLLBACK left on
    // the user's own session.
    case stillOpen
    // The connection went before the server answered the COMMIT.
    case unconfirmed

    internal var keepsWork: Bool? {
        switch self {
        case .committed: true
        case .rolledBack: false
        case .stillOpen, .unconfirmed: nil
        }
    }
}

internal struct WriteTransactionEnding: Sendable {
    internal let outcome: WriteTransactionOutcome
    // The COMMIT or ROLLBACK the server refused, or the error that ended its connection.
    internal var failure: (any Error)?
    // Stop came before the COMMIT went out, so it rolled back instead.
    internal var wasStopped = false
    // The owner closed the connection to end the transaction, so nothing more can be sent through it.
    internal var closedConnection = false

    // A ROLLBACK the server refused on the user's own session, which keeps the transaction and what ran in it.
    internal var leftOpen: Bool {
        outcome == .stillOpen && failure != nil
    }

    // For a commit: throws unless the work was committed or joined a transaction someone else ends.
    internal func check() throws {
        // A transaction a Stop could not roll back outranks the Stop.
        if leftOpen { throw WriteTransactionOutcomeError(outcome: .stillOpen, underlying: failure) }
        if wasStopped { throw CancellationError() }
        switch outcome {
        case .committed:
            return
        case .stillOpen where failure == nil:
            return
        case .stillOpen, .unconfirmed:
            throw WriteTransactionOutcomeError(outcome: outcome, underlying: failure)
        case .rolledBack:
            throw failure ?? CancellationError()
        }
    }

    // For a rollback after `cause`: the cause, unless the transaction outlived it.
    internal func error(after cause: any Error) -> any Error {
        leftOpen ? WriteTransactionOutcomeError(outcome: .stillOpen, underlying: cause) : cause
    }
}

// For a path with no report of its own to carry an outcome the user has to act on.
internal struct WriteTransactionOutcomeError: LocalizedError {
    internal let outcome: WriteTransactionOutcome
    internal let underlying: (any Error)?

    internal var errorDescription: String? {
        let text = switch outcome {
        case .stillOpen:
            String(localized: "The server refused the rollback, so the transaction is still open on this connection. Roll it back before you go on.")
        case .unconfirmed:
            String(localized: "The connection closed before the server answered the commit, so TablePro cannot tell whether the change was kept.")
        case .committed, .rolledBack:
            underlying?.localizedDescription ?? ""
        }
        guard let underlying, outcome == .stillOpen || outcome == .unconfirmed,
              !(underlying is CancellationError) else { return text }
        return "\(text)\n\n\(underlying.localizedDescription)"
    }
}

// The calls the owner makes, on the host driver or its plugin. `closeIfPooled` ends the connection, which rolls back
// what it holds, and answers false for the user's own session, which the app keeps.
internal struct WriteTransactionChannel: Sendable {
    internal let family: TransactionEngineFamily
    internal let supportsTransactions: Bool
    internal let readState: @Sendable () async -> PluginSessionTransactionState
    internal let begin: @Sendable (PluginTransactionAccessMode) async throws -> Void
    internal let commit: @Sendable () async throws -> Void
    internal let rollback: @Sendable () async throws -> Void
    internal let hasLostConnection: @Sendable () -> Bool
    internal let closeIfPooled: @Sendable () async -> Bool
}

internal extension WriteTransactionChannel {
    // `supportsTransactions` for a caller that already knows: an engine that declares transactional DDL has them.
    static func host(_ driver: DatabaseDriver, supportsTransactions: Bool? = nil) -> WriteTransactionChannel {
        WriteTransactionChannel(
            family: TransactionEngineFamily.of(driver.connection.type),
            supportsTransactions: supportsTransactions ?? driver.supportsTransactions,
            readState: { await driver.heldSessionTransactionState() },
            begin: { try await driver.beginTransaction(mode: $0) },
            commit: { try await driver.commitTransaction() },
            rollback: { try await driver.rollbackTransaction() },
            hasLostConnection: { driver.hasLostConnection },
            closeIfPooled: { await driver.closeIfPooled() }
        )
    }

    // The statements go to the plugin; the pool reads the host's status, so the host is the one closed.
    static func plugin(_ plugin: any PluginDatabaseDriver, host: DatabaseDriver) -> WriteTransactionChannel {
        WriteTransactionChannel(
            family: TransactionEngineFamily.of(host.connection.type),
            supportsTransactions: plugin.supportsTransactions,
            readState: { plugin.supportsTransactions ? await plugin.sessionTransactionState() : .unknown },
            begin: { try await plugin.beginTransaction(mode: $0) },
            commit: { try await plugin.commitTransaction() },
            rollback: { try await plugin.rollbackTransaction() },
            hasLostConnection: { host.hasLostConnection },
            closeIfPooled: { await host.closeIfPooled() }
        )
    }
}

internal extension DatabaseDriver {
    // A pooled connection is closed and the pool drops it; the user's own session stays, since closing it would take
    // their transaction, temp tables and settings with it.
    func closeIfPooled() async -> Bool {
        let connectionId = connection.id
        let isUserSession = await MainActor.run { DatabaseManager.shared.isUserSession(self, for: connectionId) }
        guard !isUserSession else { return false }
        disconnect()
        await MainActor.run { DatabaseManager.shared.forgetVerification(for: connectionId) }
        return true
    }
}

// The transaction one app-owned write runs in: whether the app owns it, and what became of it. It owns one only once
// BEGIN succeeds, sends BEGIN, COMMIT and ROLLBACK and the probe that decides ownership shielded from task
// cancellation, reads Stop once more right before COMMIT, and settles once.
internal final class AppWriteTransaction: @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "AppWriteTransaction")

    internal let owner: WriteTransactionOwner
    // What the session held before the write, read once.
    internal let initialState: PluginSessionTransactionState
    private let channel: WriteTransactionChannel
    private let isStopped: @Sendable () -> Bool
    private let onEnd: (@Sendable (WriteTransactionOutcome) -> Void)?
    // A Teradata ANSI session opens a transaction with any request and ends it only with COMMIT or ROLLBACK, so work
    // the app did not wrap is committed when it settles.
    private let adoptsImplicit: Bool
    private let lock = NSLock()
    private var holdsTransaction = false
    private var settled: WriteTransactionEnding?

    private init(
        owner: WriteTransactionOwner,
        initialState: PluginSessionTransactionState,
        channel: WriteTransactionChannel,
        adoptsImplicit: Bool,
        isStopped: @escaping @Sendable () -> Bool,
        onEnd: (@Sendable (WriteTransactionOutcome) -> Void)?
    ) {
        self.owner = owner
        self.initialState = initialState
        self.channel = channel
        self.adoptsImplicit = adoptsImplicit
        self.isStopped = isStopped
        self.onEnd = onEnd
    }

    // `wraps` false runs the work outside a transaction of the app's own. `sessionState` is a shielded read the caller
    // already made. A Stop before BEGIN throws with nothing sent; one during it rolls back and throws.
    internal static func begin(
        on channel: WriteTransactionChannel,
        commitMode: ConnectionCommitMode,
        mode: PluginTransactionAccessMode = .readWrite,
        wraps: Bool = true,
        sessionState: PluginSessionTransactionState? = nil,
        isStopped: @escaping @Sendable () -> Bool = { false },
        onEnd: (@Sendable (WriteTransactionOutcome) -> Void)? = nil
    ) async throws -> AppWriteTransaction {
        let state: PluginSessionTransactionState = if let sessionState { sessionState } else { await readState(channel) }
        let owner = WriteTransactionOwner.resolve(
            supportsTransactions: channel.supportsTransactions,
            sessionState: state,
            commitMode: commitMode
        )
        let sendsBegin = wraps && owner.sendsBegin
        let transaction = AppWriteTransaction(
            owner: owner,
            initialState: state,
            channel: channel,
            adoptsImplicit: !sendsBegin && owner != .session && owner != .none
                && channel.family.unwrappedWorkStaysOpen && state == .idle,
            isStopped: isStopped,
            onEnd: onEnd
        )
        guard sendsBegin else { return transaction }
        if Task.isCancelled || isStopped() { throw CancellationError() }
        try await TaskCancellationShield.run { try await channel.begin(mode) }
        transaction.lock.withLock { transaction.holdsTransaction = true }
        if owner == .held { ManualCommit.turnHold?.mark(true) }
        if Task.isCancelled || isStopped() {
            let rolled = await transaction.rollback()
            if rolled.leftOpen { throw WriteTransactionOutcomeError(outcome: .stillOpen, underlying: rolled.failure) }
            throw CancellationError()
        }
        return transaction
    }

    // Whether the app holds a transaction it has yet to end.
    internal var isOpen: Bool {
        lock.withLock { holdsTransaction }
    }

    internal var ending: WriteTransactionEnding? {
        lock.withLock { settled }
    }

    internal func finish(keeping: Bool) async -> WriteTransactionEnding {
        keeping ? await commit() : await rollback()
    }

    // `knownState` is a read the caller made right before, with its own Stop check after it.
    internal func commit(knownState: PluginSessionTransactionState? = nil) async -> WriteTransactionEnding {
        if let settled = ending { return settled }
        guard isOpen else { return await settleUnwrapped() }
        return await commitHeld(readsStop: true, knownState: knownState)
    }

    private func commitHeld(readsStop: Bool, knownState: PluginSessionTransactionState?) async -> WriteTransactionEnding {
        // Manual Commit: the work waits in the transaction for the user's Commit.
        if owner == .held { return settle(WriteTransactionEnding(outcome: .stillOpen)) }
        let state: PluginSessionTransactionState = if let knownState { knownState } else { await Self.readState(channel) }
        // After the read, so a Stop during it rolls back too.
        if readsStop, Task.isCancelled || isStopped() {
            var rolled = await rollback()
            rolled.wasStopped = true
            return rolled
        }
        // PostgreSQL answers a COMMIT in an aborted block with ROLLBACK and no error.
        if channel.family.failedStatementAbortsTransaction, state == .abortedTransaction {
            return await rollback()
        }
        let channel = self.channel
        do {
            try await TaskCancellationShield.run { try await channel.commit() }
            return settle(WriteTransactionEnding(outcome: .committed))
        } catch {
            Self.logger.error("Commit failed: \(error.publicLogShape, privacy: .public)")
            if Self.lostConnection(error, channel) {
                let closed = await channel.closeIfPooled()
                return settle(WriteTransactionEnding(outcome: .unconfirmed, failure: error, closedConnection: closed))
            }
            // A refused COMMIT ends the transaction on most engines; one that keeps it is rolled back.
            let after = await Self.readState(channel)
            if after == .idle {
                return settle(WriteTransactionEnding(outcome: .rolledBack, failure: error))
            }
            return await rollbackAfterFailedCommit(error, sessionCanTell: after != .unknown)
        }
    }

    // A session that cannot say where it stands may have lost the COMMIT's reply rather than had it refused, and closing
    // the connection then takes back nothing the server already kept.
    private func rollbackAfterFailedCommit(_ commitError: any Error, sessionCanTell: Bool) async -> WriteTransactionEnding {
        let channel = self.channel
        do {
            try await TaskCancellationShield.run { try await channel.rollback() }
            return settle(WriteTransactionEnding(outcome: .rolledBack, failure: commitError))
        } catch {
            Self.logger.error("Rollback after a failed commit failed: \(error.publicLogShape, privacy: .public)")
            if !sessionCanTell || Self.lostConnection(error, channel) {
                let closed = await channel.closeIfPooled()
                return settle(WriteTransactionEnding(outcome: .unconfirmed, failure: commitError, closedConnection: closed))
            }
            if await Self.readState(channel) == .idle {
                return settle(WriteTransactionEnding(outcome: .rolledBack, failure: commitError))
            }
            if await channel.closeIfPooled() {
                return settle(WriteTransactionEnding(outcome: .rolledBack, failure: commitError, closedConnection: true))
            }
            return settle(WriteTransactionEnding(outcome: .stillOpen, failure: commitError))
        }
    }

    internal func rollback() async -> WriteTransactionEnding {
        if let settled = ending { return settled }
        guard isOpen else { return await settleUnwrapped() }
        let channel = self.channel
        do {
            try await TaskCancellationShield.run { try await channel.rollback() }
            if owner == .held { ManualCommit.turnHold?.mark(false) }
            return settle(WriteTransactionEnding(outcome: .rolledBack))
        } catch {
            Self.logger.error("Rollback failed: \(error.publicLogShape, privacy: .public)")
            // A connection that is gone takes its transaction with it.
            if Self.lostConnection(error, channel) {
                let closed = await channel.closeIfPooled()
                return settle(WriteTransactionEnding(outcome: .rolledBack, failure: error, closedConnection: closed))
            }
            if await Self.readState(channel) == .idle {
                return settle(WriteTransactionEnding(outcome: .rolledBack, failure: error))
            }
            if await channel.closeIfPooled() {
                return settle(WriteTransactionEnding(outcome: .rolledBack, failure: error, closedConnection: true))
            }
            return settle(WriteTransactionEnding(outcome: .stillOpen, failure: error))
        }
    }

    // The session reports no transaction before the app ended its own: the server ended it, keeping or dropping the
    // work, and nothing is sent.
    internal func endedByServer() -> WriteTransactionEnding {
        if let settled = ending { return settled }
        if owner == .held { ManualCommit.turnHold?.mark(false) }
        return settle(WriteTransactionEnding(outcome: .unconfirmed))
    }

    private func settleUnwrapped() async -> WriteTransactionEnding {
        switch owner {
        case .session, .held:
            return settle(WriteTransactionEnding(outcome: .stillOpen))
        case .app, .none:
            guard adoptsImplicit, await Self.readState(channel) == .inTransaction else {
                return settle(WriteTransactionEnding(outcome: .committed))
            }
            // Nobody asked for a transaction, so a Stop keeps what ran as an unwrapped run does.
            lock.withLock { holdsTransaction = true }
            return await commitHeld(readsStop: false, knownState: .inTransaction)
        }
    }

    private func settle(_ ending: WriteTransactionEnding) -> WriteTransactionEnding {
        let first = lock.withLock { () -> WriteTransactionEnding? in
            guard settled == nil else { return nil }
            settled = ending
            holdsTransaction = false
            return ending
        }
        guard let first else { return self.ending ?? ending }
        onEnd?(first.outcome)
        return first
    }

    // Shielded, since a Stop during the read makes FreeTDS answer unknown and the app would then nest a BEGIN.
    private static func readState(_ channel: WriteTransactionChannel) async -> PluginSessionTransactionState {
        guard channel.supportsTransactions else { return .unknown }
        return (try? await TaskCancellationShield.run { await channel.readState() }) ?? .unknown
    }

    private static func lostConnection(_ error: any Error, _ channel: WriteTransactionChannel) -> Bool {
        CommitOutcomeDiagnosis.isConnectionLoss(error) || channel.hasLostConnection()
    }
}
