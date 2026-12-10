//
//  DatabaseManager+SchemaChangeHold.swift
//  TablePro
//

import AppKit
import Foundation

typealias SchemaChangeHoldConfirmation = @MainActor @Sendable () async -> Bool

extension DatabaseManager {
    // On its own connection a schema change queues behind the open transaction's locks, and Stop cannot reach it.
    static let confirmSchemaChangeBesideHold: SchemaChangeHoldConfirmation = {
        await AlertHelper.confirm(
            title: String(localized: "Apply This Change While a Transaction Is Open?"),
            message: String(
                localized: "It runs on its own connection, so it can wait until you commit or roll back the open transaction."
            ),
            confirmButton: String(localized: "Apply")
        )
    }

    func confirmSchemaChange(
        on route: ScopedDriverRoute,
        connectionId: UUID,
        confirmation: SchemaChangeHoldConfirmation
    ) async throws {
        guard route.isPooled, !sessionTransactions.holds(for: connectionId).isEmpty else { return }
        guard await confirmation() else {
            throw ExecutionGateError.cancelledByUser(String(localized: "The change did not run."))
        }
    }

    // A BEGIN on the session driver joins what a tab left open and its COMMIT ends that, so the DDL joins it instead.
    // A trigger plan already chose its transactional strategy, so it skips the DDL check.
    nonisolated static func wrapsSchemaChange(
        on driver: DatabaseDriver,
        isPooled: Bool,
        checksTransactionalDDL: Bool = true
    ) async -> Bool {
        if checksTransactionalDDL, !wrapsDDLInTransaction(driver) { return false }
        guard !isPooled else { return true }
        return await driver.heldSessionTransactionState().permitsAppTransaction
    }
}
