//
//  IdentityInsertSession.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

// What closing a session did to the transaction it held.
internal enum SessionCloseLoss: Equatable, Sendable {
    case rolledBack
    // The session could not say.
    case unconfirmed
}

// `SET IDENTITY_INSERT` for one lease, on the driver that writes its rows. The setting ends with the session and not
// with the lease or a rollback, so a session that will not turn it off is closed before later work can take it.
internal final class IdentityInsertSession: Sendable {
    fileprivate static let logger = Logger(subsystem: "com.TablePro", category: "IdentityInsertSession")

    private enum State: Equatable {
        case off
        case on(ExplicitIdentityInsert.SessionStatements)
        // Its OFF failed, so the server may hold it either way.
        case unknown(ExplicitIdentityInsert.SessionStatements)
    }

    internal enum Settlement: Equatable, Sendable {
        case open
        // The setting would not go off, so the session was closed.
        case closed(SessionCloseLoss?)
    }

    private let state = OSAllocatedUnfairLock(initialState: State.off)
    private let settlement = OSAllocatedUnfairLock<Settlement?>(initialState: nil)
    // How the last transaction on this session ended, so closing it after a confirmed COMMIT loses nothing.
    private let transactionEnding = OSAllocatedUnfairLock<WriteTransactionOutcome?>(initialState: nil)
    // The table the session held before this one took the setting, turned back on once this one lets it go. DM8 moves
    // it without a word, and SQL Server takes it from the user when the table is the same one.
    private let displaced = OSAllocatedUnfairLock<String?>(initialState: nil)
    private let driver: DatabaseDriver

    internal init(_ driver: DatabaseDriver) {
        self.driver = driver
    }

    // Settled after `body`, so after the transaction it opened has ended. `failure` reads the error of a body that
    // returns its failure instead of throwing it.
    internal static func withSession<T>(
        on driver: DatabaseDriver,
        failure: (T) -> (any Error)? = { _ in nil },
        _ body: (IdentityInsertSession) async throws -> T
    ) async throws -> T {
        let session = IdentityInsertSession(driver)
        let outcome: Result<T, any Error>
        do {
            outcome = .success(try await body(session))
        } catch {
            outcome = .failure(error)
        }
        guard case .closed(let loss?) = await session.settle() else { return try outcome.get() }
        switch outcome {
        case .success(let value): throw IdentityInsertSessionClosedError(loss: loss, firstFailure: failure(value))
        case .failure(let error): throw IdentityInsertSessionClosedError(loss: loss, firstFailure: error)
        }
    }

    internal func record(_ outcome: WriteTransactionOutcome) {
        transactionEnding.withLock { $0 = outcome }
    }

    internal func isOn(for statements: ExplicitIdentityInsert.SessionStatements) -> Bool {
        state.withLock { $0 == .on(statements) }
    }

    internal var isOff: Bool {
        state.withLock { $0 == .off }
    }

    // Shielded, so a failure is the server's refusal and never a Stop that leaves the answer unread.
    internal func turnOn(_ statements: ExplicitIdentityInsert.SessionStatements) async throws {
        guard !isOn(for: statements) else { return }
        try await turnOff()
        try Task.checkCancellation()
        if case .table(let held) = driver.identityInsertHolder {
            displaced.withLock { $0 = $0 ?? held }
        }
        let driver = self.driver
        try await TaskCancellationShield.run {
            _ = try await driver.execute(query: statements.open, context: PluginStatementContext())
        }
        state.withLock { $0 = .on(statements) }
    }

    internal func turnOff() async throws {
        let statements: ExplicitIdentityInsert.SessionStatements
        switch state.withLock({ $0 }) {
        case .off: return
        case .on(let held), .unknown(let held): statements = held
        }
        let driver = self.driver
        do {
            // A Stop is often what ends the copy, and Dameng drops a statement a cancelled task sends.
            try await TaskCancellationShield.run {
                _ = try await driver.execute(query: statements.close, context: .hostCleanup)
            }
            state.withLock { $0 = .off }
        } catch {
            state.withLock { $0 = .unknown(statements) }
            throw error
        }
    }

    internal func close() async {
        do {
            try await turnOff()
        } catch {
            Self.logger.error("Turning IDENTITY_INSERT off failed: \(error.publicLogShape, privacy: .public)")
            return
        }
        await restoreDisplaced()
    }

    private func restoreDisplaced() async {
        guard let held = displaced.withLock({ table -> String? in
            defer { table = nil }
            return table
        }) else { return }
        await driver.restoreIdentityInsert(.table(held))
    }

    // Tried once more, since a failed transaction can refuse an OFF that goes through after it ended. Settled once:
    // a later call answers the same.
    internal func settle() async -> Settlement {
        if let settled = settlement.withLock({ $0 }) { return settled }
        await close()
        let settled: Settlement
        if isOff {
            settled = .open
        } else {
            Self.logger.error("IDENTITY_INSERT could not be turned off, so its session is closed")
            settled = .closed(await driver.closingUnsettledSession(after: transactionEnding.withLock { $0 }))
        }
        settlement.withLock { $0 = settled }
        return settled
    }
}

internal extension DatabaseDriver {
    // Turns IDENTITY_INSERT back on for the table the session held before an app write moved it. On SQL Server the ON
    // is for a table that already holds it or one the server refused to move, so it changes nothing there.
    func restoreIdentityInsert(_ held: ExplicitIdentityInsert.Holder) async {
        guard case .table(let table) = held, identityInsertHolder != held, status == .connected, !hasLostConnection
        else { return }
        do {
            try await TaskCancellationShield.run {
                _ = try await self.execute(query: "SET IDENTITY_INSERT \(table) ON", context: .hostCleanup)
            }
        } catch {
            IdentityInsertSession.logger.error(
                "Turning IDENTITY_INSERT back on for the session's table failed: \(error.publicLogShape, privacy: .public)"
            )
        }
    }

    // For a session setting that will not go back. Asked of the host driver and not its plugin: the pool drops an entry
    // by the host driver's own status, and a session's connection is redialed once a check finds it gone. Nil when the
    // session held no transaction, or when `ending` says the server already answered the one that held the rows.
    @discardableResult
    func closingUnsettledSession(after ending: WriteTransactionOutcome? = nil) async -> SessionCloseLoss? {
        let connectionId = connection.id
        let held = await shieldedSessionTransactionState()
        disconnect()
        await MainActor.run { DatabaseManager.shared.forgetVerification(for: connectionId) }
        guard supportsTransactions else { return nil }
        if ending == .committed || ending == .rolledBack, !held.holdsUserTransaction { return nil }
        if held.holdsUserTransaction { return .rolledBack }
        return held == .unknown ? .unconfirmed : nil
    }
}

internal struct IdentityInsertSessionClosedError: LocalizedError {
    internal var loss = SessionCloseLoss.rolledBack
    internal var firstFailure: (any Error)?

    internal var errorDescription: String? {
        let closed = switch loss {
        case .rolledBack:
            String(localized: """
                The server did not turn IDENTITY_INSERT off, so TablePro closed the session. The rows written in its \
                open transaction were rolled back.
                """)
        case .unconfirmed:
            String(localized: """
                The server did not turn IDENTITY_INSERT off, so TablePro closed the session. It could not confirm whether \
                the rows it wrote were kept. Check the target before you run this again.
                """)
        }
        // A Stop is no reason to show beside it.
        guard let firstFailure, !(firstFailure is CancellationError),
              !(firstFailure is PluginImportCancellationError) else { return closed }
        return "\(closed)\n\n\(firstFailure.localizedDescription)"
    }
}
