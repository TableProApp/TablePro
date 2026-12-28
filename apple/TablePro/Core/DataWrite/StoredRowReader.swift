//
//  StoredRowReader.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

// Runs a save's `StoredRowRead` inside its transaction, where no one else can change the rows. A read that fails leaves
// the save as it was, and the record with what was sent.
struct StoredRowReader {
    private enum Protection {
        case notNeeded
        case savepoint(TransactionSavepoint)
        // Nothing holds the rows, or a failed read would take the transaction with it.
        case unavailable
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "StoredRowReader")

    private let read: StoredRowRead
    private let family: TransactionEngineFamily
    // Whether every row read back is one this save wrote.
    private var readsOwnRows = true

    init?(_ plan: DataWritePlan) {
        guard let read = plan.storedRowRead else { return nil }
        self.read = read
        family = TransactionEngineFamily.of(plan.databaseType)
    }

    // MySQL rolls the whole transaction back for a deadlock and then answers COMMIT as if it had kept the work. A
    // savepoint that is gone is what tells.
    private var savepoint: TransactionSavepoint? {
        family.failedStatementAbortsTransaction || family == .mysql
            ? TransactionSavepoint.of(family, name: "tablepro_stored_rows") : nil
    }

    // MARK: - Around the save

    // Opens the save's transaction, and tries a savepoint in it the first time a connection needs one. Some servers that
    // speak the PostgreSQL protocol, Redshift among them, refuse it, which aborts the transaction while it is empty.
    func begin(_ open: () async throws -> AppWriteTransaction, on driver: DatabaseDriver) async throws -> AppWriteTransaction {
        let transaction = try await open()
        guard family.failedStatementAbortsTransaction, driver.takesSavepoints == nil, transaction.isOpen,
              let savepoint, let refusal = await savepointRefusal(savepoint, on: driver)
        else { return transaction }
        let ended = await transaction.rollback()
        guard ended.outcome == .rolledBack, !ended.closedConnection else { throw ended.error(after: refusal) }
        return try await open()
    }

    // A new row the table ignored, or an update a policy or a trigger skipped, leaves someone else's values to be read.
    mutating func ran(_ step: DataWriteStep, rowsAffected: Int) {
        guard step.rowKind != .delete, rowsAffected < (step.expectedRowCount ?? 1) else { return }
        readsOwnRows = false
    }

    func values(in transaction: AppWriteTransaction, on driver: DatabaseDriver) async throws -> StoredRowValues {
        guard readsOwnRows else { return [:] }
        return try await attempt(under: protection(in: transaction, on: driver), on: driver) { () async throws -> StoredRowValues in
            guard try await locksRows(on: driver) else { return [:] }
            return try await read.run(on: driver)
        } ?? [:]
    }

    // MARK: - Protection

    // A MyISAM table takes each write at once, so another session can change the row before it is read back.
    private func locksRows(on driver: DatabaseDriver) async throws -> Bool {
        guard DataSyncTransactionality.needsStorageEngines(read.databaseType) else { return true }
        guard let engine = try await driver.fetchTableMetadata(tableName: read.tableName, schema: nil).engine,
              !engine.isEmpty
        else { return false }
        return !DataSyncTransactionality.cannotRollBack(storageEngine: engine, databaseType: read.databaseType)
    }

    private func protection(in transaction: AppWriteTransaction, on driver: DatabaseDriver) -> Protection {
        guard transaction.isOpen || (transaction.owner == .session && transaction.initialState == .inTransaction) else {
            return .unavailable
        }
        guard let savepoint else { return family.failedStatementAbortsTransaction ? .unavailable : .notNeeded }
        guard family.failedStatementAbortsTransaction, driver.takesSavepoints != true else { return .savepoint(savepoint) }
        return .unavailable
    }

    private func savepointRefusal(_ savepoint: TransactionSavepoint, on driver: DatabaseDriver) async -> (any Error)? {
        do {
            _ = try await driver.execute(query: savepoint.open)
            if let release = savepoint.release { _ = try await driver.execute(query: release) }
            driver.noteTakesSavepoints(true)
            return nil
        } catch {
            Self.logger.info("The server took no savepoint: \(error.publicLogShape, privacy: .public)")
            if !Task.isCancelled, !driver.hasLostConnection { driver.noteTakesSavepoints(false) }
            return error
        }
    }

    // Nil when the read failed. Throws only when the failure took the transaction, and the save's writes, with it.
    private func attempt<Value>(
        under protection: Protection,
        on driver: DatabaseDriver,
        _ body: () async throws -> Value
    ) async throws -> Value? {
        let savepoint: TransactionSavepoint?
        switch protection {
        case .unavailable:
            return nil
        case .notNeeded:
            savepoint = nil
        case .savepoint(let taken):
            savepoint = taken
        }
        if let savepoint {
            do {
                _ = try await driver.execute(query: savepoint.open)
            } catch {
                Self.logger.info("The server took no savepoint: \(error.publicLogShape, privacy: .public)")
                if await transactionEnded(on: driver) { throw error }
                return nil
            }
        }
        do {
            let value = try await body()
            if let release = savepoint?.release { _ = try await driver.execute(query: release) }
            return value
        } catch {
            Self.logger.warning("Reading the saved rows back failed: \(error.publicLogShape, privacy: .public)")
            let isUsable: Bool = switch protection {
            case .savepoint(let taken): await recovers(taken, on: driver)
            case .notNeeded: await !transactionEnded(on: driver)
            case .unavailable: true
            }
            guard isUsable else { throw error }
            return nil
        }
    }

    // Manual Commit reports the save without asking the server again, so a transaction that is gone has to be said here.
    private func transactionEnded(on driver: DatabaseDriver) async -> Bool {
        guard !driver.hasLostConnection else { return true }
        let state = await driver.shieldedSessionTransactionState()
        return state == .abortedTransaction || state == .idle
    }

    // Shielded, since a Stop cancels this task and the transaction has to be usable whatever ended the read.
    private func recovers(_ savepoint: TransactionSavepoint, on driver: DatabaseDriver) async -> Bool {
        do {
            _ = try await TaskCancellationShield.run {
                try await driver.execute(query: savepoint.rollback, context: .hostCleanup)
            }
            return true
        } catch {
            Self.logger.error("The savepoint is gone: \(error.publicLogShape, privacy: .public)")
        }
        // An error reply carries no session state, so a statement that succeeds has to bring it.
        _ = try? await TaskCancellationShield.run {
            try await driver.execute(query: "SELECT 1", context: .hostCleanup)
        }
        return await driver.shieldedSessionTransactionState() == .inTransaction
    }
}
