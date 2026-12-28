//
//  DataWriteExecutor.swift
//  TablePro
//
//  Runs a plan and holds the server to it.
//
//  The save path used to throw away every result with `_ =`, so the app could not tell a statement
//  that changed the one row it meant to change from one that changed a thousand. That is not only
//  a reporting problem: on a table with no primary key the generated WHERE is built from every
//  column, so two identical rows are indistinguishable and one edit rewrites both. Comparing the
//  affected count against the count the plan expected is what catches it, and inside a transaction
//  it is caught before it lands.
//
//  For a keyed write the comparison is `actual > expected`, and for a keyed UPDATE also `actual <
//  expected` where the count is the rows it matched (`DataWriteRowCounts`, or a driver's own
//  `PluginRowWrite.expectedRowCount`): a short one means the row was not written, deleted or
//  rekeyed since it was read, kept out by row-level security, or skipped by a trigger.
//
//  A keyless write is held to both ends. It finds its row by matching every column against the text
//  the grid read, and that match can simply find nothing: measured on MySQL 8.4.11 and OceanBase
//  4.4.2.1, a row holding a FLOAT or a JSON column matched zero rows, the statement wrote nothing,
//  and the save reported success while the edit disappeared on the next reload. Only the engines
//  whose drivers report a real count can be held to it, which `DataWriteRowCounts` decides.
//

import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

struct DataWriteStepResult: Sendable {
    let executionTime: TimeInterval
    let rowsAffected: Int
    let wasVerified: Bool
}

/// What a run of the plan did: one result per step that ran, plus the prologue and epilogue
/// statements that were executed around them, which still belong in query history.
struct DataWriteRun: Sendable {
    let results: [DataWriteStepResult]
    let sideStatements: [String]
    // What `DataWritePlan.valueTypeReads` read, by row operation and column.
    var valueTypes: [Int: [Int: String]] = [:]
    // Empty when the plan asked for no read, or it failed.
    var storedRows: StoredRowValues = [:]
}

/// Some of the batch reached the server and the app cannot take it back.
///
/// Distinct from `DataWriteError` on purpose: that one is an `Equatable` enum whose cases are
/// compared in tests, and results do not belong in it. Modelled on `PrincipalApplyError`, which
/// reports the same shape for principals.
struct DataWritePartialCommitError: LocalizedError {
    /// What became of the statements that ran, which decides what the user is told to do next.
    enum Disposition: Equatable {
        /// Committed as they ran, either by an engine without transactions or because the rollback
        /// itself failed. Running the save again would write them a second time.
        case written
        /// Pending inside a transaction the user already had open, which the app must not end.
        case pendingInSessionTransaction
        // The connection went before the server answered the COMMIT.
        case unconfirmed
    }

    let committed: [DataWriteStepResult]
    let totalStatements: Int
    let engine: String
    let disposition: Disposition
    let underlying: any Error

    var errorDescription: String? {
        underlying.localizedDescription
    }

    var partialCommitMessage: String {
        switch disposition {
        case .written:
            return String.localizedStringWithFormat(
                String(
                    localized: "%1$lld of %2$lld statements were already written, and %3$@ cannot roll them back."
                ),
                committed.count, totalStatements, engine
            )
        case .pendingInSessionTransaction:
            return String.localizedStringWithFormat(
                String(
                    localized: "%1$lld of %2$lld statements ran inside the transaction already open on this connection."
                ),
                committed.count, totalStatements
            )
        case .unconfirmed:
            return String(localized: "The connection closed before the server answered the commit, so TablePro cannot tell whether the save was kept.")
        }
    }

    var recoverySuggestion: String? {
        switch disposition {
        case .written:
            return String(
                localized: "Refresh the table to see what was written. Saving again would write those rows a second time."
            )
        case .pendingInSessionTransaction:
            return String(localized: "Roll the transaction back to discard them, or commit it to keep them.")
        case .unconfirmed:
            return String(localized: "Refresh the table to see whether the change was saved before you save again.")
        }
    }
}

// The COMMIT's answer never came; its own error is the transaction's settled failure.
private struct DataWriteUnconfirmedCommit: Error {}

enum DataWriteExecutor {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "DataWriteExecutor")

    // The rollback and the epilogue share the statements' lease: resolving a driver again can reach a released
    // handle or another database. `context` is what an external caller's approval covered.
    nonisolated static func run(
        _ plan: DataWritePlan,
        mode: PluginTransactionAccessMode = .readWrite,
        commitMode: ConnectionCommitMode,
        on driver: DatabaseDriver,
        context: PluginStatementContext? = nil
    ) async throws -> DataWriteRun {
        // A save that writes an identity value takes IDENTITY_INSERT, which DM8 moves off the user's table silently.
        let heldIdentityInsert = driver.identityInsertHolder
        do {
            let run = try await runSteps(plan, mode: mode, commitMode: commitMode, on: driver, context: context)
            await driver.restoreIdentityInsert(heldIdentityInsert)
            return run
        } catch {
            await driver.restoreIdentityInsert(heldIdentityInsert)
            throw error
        }
    }

    nonisolated private static func runSteps(
        _ plan: DataWritePlan,
        mode: PluginTransactionAccessMode,
        commitMode: ConnectionCommitMode,
        on driver: DatabaseDriver,
        context: PluginStatementContext?
    ) async throws -> DataWriteRun {
        let steps = plan.steps.filter { !$0.statement.sql.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        guard !steps.isEmpty || !plan.prologue.isEmpty else { return DataWriteRun(results: [], sideStatements: []) }

        // A write Manual Commit can't hold would commit with no Commit pressed, so it is refused before anything runs.
        if commitMode == .manual {
            guard plan.prologue.isEmpty, plan.epilogue.isEmpty else { throw ManualCommitSessionOptionsRefusal() }
            let state = await driver.shieldedSessionTransactionState()
            try ManualCommit.refuseUnheldWrite(supportsTransactions: driver.supportsTransactions, sessionState: state)
        }

        let endsSegment = definitionSteps(steps, of: plan)
        if endsSegment.contains(true) {
            try await refuseDefinitions(on: driver, commitMode: commitMode)
        }

        // A row a lookup cannot find on its own refuses the save before anything is written. Each step reads its
        // lookup again right before it runs, since the steps ahead of it can move or change its rows.
        for step in steps {
            guard let lookup = step.lookup else { continue }
            _ = try await rowsFound(by: lookup, for: step, on: driver)
        }

        var sideStatements: [String] = []
        var settingWasTaken = false
        // An epilogue sets a fixed value, so the scope is what gives SQLite back the foreign_keys it had.
        // Inside the user's transaction the pragma does nothing, and PostgreSQL would put a SET LOCAL value
        // back session-wide, past the transaction: there the toggles run as they always did.
        var preserved: PluginSessionScope?
        if !plan.prologue.isEmpty, !(await driver.shieldedSessionTransactionState()).holdsUserTransaction {
            preserved = await openPreservingScope(on: driver)
        }

        // What closing the session did to its transaction, when a setting the plan depends on would not go back.
        func drainEpilogue(after ending: WriteTransactionOutcome? = nil) async -> SessionCloseLoss? {
            var isSettled = true
            for statement in plan.epilogue {
                do {
                    // A Stop cancels this task, and Dameng drops a statement a cancelled task sends.
                    _ = try await TaskCancellationShield.run {
                        try await driver.execute(query: statement, context: .hostCleanup)
                    }
                    sideStatements.append(statement)
                } catch {
                    isSettled = false
                    logger.warning(
                        "Epilogue statement failed '\(statement, privacy: .private)': \(error.publicLogShape, privacy: .public)"
                    )
                }
            }
            await closePreservingScope(preserved, on: driver)
            // A server that took no setting has none to keep, and closing would roll the user's own work back.
            guard !isSettled, plan.prologueIsRequired, settingWasTaken else { return nil }
            return await driver.closingUnsettledSession(after: ending)
        }

        for statement in plan.prologue {
            do {
                if plan.prologueIsRequired {
                    // Shielded, so a Stop cannot leave it unknown whether the server took the setting.
                    _ = try await TaskCancellationShield.run { try await driver.execute(query: statement) }
                } else {
                    _ = try await driver.execute(query: statement)
                }
                sideStatements.append(statement)
                settingWasTaken = true
            } catch {
                logger.warning(
                    "Prologue statement failed '\(statement, privacy: .private)': \(error.publicLogShape, privacy: .public)"
                )
                guard !plan.prologueIsRequired else {
                    if let loss = await drainEpilogue() {
                        throw IdentityInsertSessionClosedError(loss: loss, firstFailure: error)
                    }
                    throw error
                }
            }
        }

        // Asked inside the lease that runs the statements, so nothing opens a transaction before the first write.
        let begin = { try await AppWriteTransaction.begin(on: .host(driver), commitMode: commitMode, mode: mode) }
        var storedRows = StoredRowReader(plan)
        var transaction: AppWriteTransaction
        do {
            if let storedRows {
                transaction = try await storedRows.begin(begin, on: driver)
            } else {
                transaction = try await begin()
            }
        } catch {
            if let loss = await drainEpilogue() { throw IdentityInsertSessionClosedError(loss: loss, firstFailure: error) }
            throw error
        }
        let owner = transaction.owner
        var results: [DataWriteStepResult] = []
        var storedValues: StoredRowValues = [:]
        let engineCountsMatchedRows = DataWriteRowCounts.countsMatchedRows(for: plan.databaseType)
        // A delete earlier in the save can cascade to a row a later update edits, which then matches nothing.
        var ranDelete = false
        let closesSegments = endsSegment.contains(true) && owner == .app
        var committedCount = 0
        var lastSegmentClosed = false
        var valueTypes: [Int: [Int: String]] = [:]

        do {
            // A failure here can end the transaction, so it stops the save rather than let the steps run outside one.
            valueTypes = try await plan.valueTypeReads?.types(on: driver) ?? [:]
            for (index, step) in steps.enumerated() {
                let start = Date()
                var statement = step.statement
                if let lookup = step.lookup {
                    let found = try await rowsFound(by: lookup, for: step, on: driver)
                    if lookup.pinsRows {
                        statement = ParameterizedStatement(
                            sql: statement.sql,
                            parameters: statement.parameters + found.flatMap { $0.map(\.asAny) }
                        )
                    }
                }
                let result = try await execute(statement, context: context, on: driver)

                let countsMatchedRows = engineCountsMatchedRows || step.countsMatchedRows
                try verify(
                    step,
                    rowsAffected: result.rowsAffected,
                    owner: owner,
                    countsAreMeaningful: countsMatchedRows,
                    // Through a view the count is whatever its trigger or rule reports.
                    holdsKeyedUpdates: countsMatchedRows && plan.viewTarget == nil && !ranDelete
                )
                storedRows?.ran(step, rowsAffected: result.rowsAffected)
                ranDelete = ranDelete || step.rowKind == .delete || step.kind == .tableOperation
                results.append(DataWriteStepResult(
                    executionTime: Date().timeIntervalSince(start),
                    rowsAffected: result.rowsAffected,
                    wasVerified: step.expectedRowCount != nil || step.lookup != nil
                ))
                // Counted as written: a check that fails cannot tell an unapplied write from a copy inserted since.
                if let check = step.lookup?.check {
                    try await confirmLanded(check, for: step, on: driver)
                }

                if closesSegments, endsSegment[index] {
                    try Self.settled(await transaction.commit())
                    committedCount = results.count
                    lastSegmentClosed = index == steps.count - 1
                    if !lastSegmentClosed {
                        transaction = try await begin()
                    }
                }
            }

            // Teradata mode answers an END TRANSACTION with no BT open with an error.
            if !lastSegmentClosed {
                storedValues = try await storedRows?.values(in: transaction, on: driver) ?? [:]
                try Self.settled(await transaction.commit())
            }
        } catch {
            let ended = await transaction.rollback()
            // A connection the owner closed took the session's settings with it, and nothing more goes through it.
            if !ended.closedConnection, let loss = await drainEpilogue(after: ended.outcome) {
                throw IdentityInsertSessionClosedError(loss: loss, firstFailure: error)
            }
            let reported = error is DataWriteUnconfirmedCommit ? (ended.failure ?? error) : error
            throw Self.outcomeError(
                reported, ended: ended, results: results, committedCount: committedCount,
                totalStatements: steps.count, engine: plan.databaseType.rawValue
            )
        }

        if let loss = await drainEpilogue(after: transaction.ending?.outcome) { throw IdentityInsertSessionClosedError(loss: loss) }
        return DataWriteRun(
            results: results, sideStatements: sideStatements, valueTypes: valueTypes, storedRows: storedValues
        )
    }

    // What a failed save says about the statements that ran, by what became of them.
    private static func outcomeError(
        _ reported: any Error,
        ended: WriteTransactionEnding,
        results: [DataWriteStepResult],
        committedCount: Int,
        totalStatements: Int,
        engine: String
    ) -> any Error {
        switch ended.outcome {
        case .unconfirmed:
            return DataWritePartialCommitError(
                committed: Array(results.prefix(committedCount)),
                totalStatements: totalStatements,
                engine: engine,
                disposition: .unconfirmed,
                underlying: reported
            )
        case .rolledBack where committedCount > 0:
            return DataWritePartialCommitError(
                committed: Array(results.prefix(committedCount)),
                totalStatements: totalStatements,
                engine: engine,
                disposition: .written,
                underlying: reported
            )
        case .rolledBack:
            return reported
        // What ran stays written, or pending in a transaction only the user ends, so a plain failure would invite a retry.
        case .committed, .stillOpen:
            guard !results.isEmpty else { return failure(reported, keptBy: ended) }
            return DataWritePartialCommitError(
                committed: results,
                totalStatements: totalStatements,
                engine: engine,
                disposition: ended.outcome == .stillOpen && committedCount == 0 ? .pendingInSessionTransaction : .written,
                underlying: reported
            )
        }
    }

    // A COMMIT that did not keep the work ends the save as a failure; the catch reads the transaction's settled outcome.
    // A refused ROLLBACK keeps even a statement that failed its row check, so the error says to end the transaction.
    private static func failure(_ error: any Error, keptBy ended: WriteTransactionEnding) -> any Error {
        guard ended.leftOpen, !(error is WriteTransactionOutcomeError) else { return error }
        guard case .tooManyRowsAffected(let table, let expected, let actual) = error as? DataWriteError else {
            return ended.error(after: error)
        }
        return ended.error(after: DataWriteError.tooManyRowsAffectedInSessionTransaction(
            table: table, expected: expected, actual: actual
        ))
    }

    private static func settled(_ ending: WriteTransactionEnding) throws {
        switch ending.outcome {
        case .committed:
            return
        case .stillOpen:
            // Refused COMMIT and ROLLBACK on the user's session: the save is pending in a transaction they have to end.
            if ending.leftOpen { throw WriteTransactionOutcomeError(outcome: .stillOpen, underlying: ending.failure) }
        case .rolledBack:
            if ending.wasStopped { throw CancellationError() }
            throw ending.failure ?? CancellationError()
        case .unconfirmed:
            throw DataWriteUnconfirmedCommit()
        }
    }

    private static func execute(
        _ statement: ParameterizedStatement,
        context: PluginStatementContext?,
        on driver: DatabaseDriver
    ) async throws -> QueryResult {
        switch (statement.parameters.isEmpty, context) {
        case (true, nil):
            return try await driver.execute(query: statement.sql)
        case (true, let context?):
            return try await driver.execute(query: statement.sql, context: context)
        case (false, nil) where statement.parameterTypeNames != nil:
            return try await driver.executeParameterized(
                query: statement.sql, parameters: statement.parameters, context: statement.context
            )
        case (false, nil):
            return try await driver.executeParameterized(query: statement.sql, parameters: statement.parameters)
        case (false, let context?):
            return try await driver.executeParameterized(
                query: statement.sql,
                parameters: statement.parameters,
                context: context
            )
        }
    }

    // Teradata takes only COMMIT or ROLLBACK after a definition statement; its truncate is a DELETE, which joins as DML.
    private static func definitionSteps(_ steps: [DataWriteStep], of plan: DataWritePlan) -> [Bool] {
        let family = TransactionEngineFamily.of(plan.databaseType)
        guard family.definitionEndsTransaction else { return Array(repeating: false, count: steps.count) }
        let grammar = SQLLexicalResolver.readings(for: plan.databaseType, session: plan.sessionLexicalState).execution
        return steps.map { AutocommitOnlyStatement.matches($0.statement.sql, family: family, grammar: grammar) }
    }

    // Refused before anything runs: the commit after a definition statement would end the transaction the session holds.
    private static func refuseDefinitions(on driver: DatabaseDriver, commitMode: ConnectionCommitMode) async throws {
        let owner = WriteTransactionOwner.resolve(
            supportsTransactions: driver.supportsTransactions,
            sessionState: await driver.shieldedSessionTransactionState(),
            commitMode: commitMode
        )
        switch owner {
        case .session:
            throw DefinitionInOpenTransactionRefusal()
        case .held:
            throw ManualCommitRefusal()
        case .app, .none:
            return
        }
    }

    private static func openPreservingScope(on driver: DatabaseDriver) async -> PluginSessionScope? {
        do {
            return try await driver.openSessionScope(for: .preserve)
        } catch {
            logger.warning("Save runs without saving the session settings: \(error.publicLogShape, privacy: .public)")
            return nil
        }
    }

    // Shielded like a rollback: a cancelled save still has to leave the session as it found it.
    private static func closePreservingScope(_ scope: PluginSessionScope?, on driver: DatabaseDriver) async {
        guard let scope else { return }
        do {
            try await TaskCancellationShield.run { try await driver.closeSessionScope(scope) }
        } catch {
            logger.error("Restoring the session settings after the save failed: \(error.publicLogShape, privacy: .public)")
        }
    }

    private static func rowsFound(
        by lookup: RowLookup,
        for step: DataWriteStep,
        on driver: DatabaseDriver
    ) async throws -> [[PluginCellValue]] {
        let table = step.tableName ?? ""
        let rows: [[PluginCellValue]]
        do {
            rows = lookup.heldTypeNames.isEmpty
                ? try await fetch(lookup.query, on: driver).rows
                : try await MySQLServerValues.execute(
                    query: lookup.query.sql, typeNames: lookup.heldTypeNames, on: driver
                ).rows
        } catch {
            throw DataWriteError.changeRefused(
                table: table,
                kind: step.rowKind,
                reason: String(
                    format: String(localized: "The row could not be looked up: %@"),
                    error.localizedDescription
                )
            )
        }
        guard rows.count != lookup.rowCount else {
            guard let row = rows.first, lookup.rowCount == 1,
                  !lookup.heldValues.allSatisfy({ row.indices.contains($0.key) && row[$0.key] == $0.value })
            else { return rows }
            logger.error("Lookup on '\(table, privacy: .private(mask: .hash))' found the row changed since it was read")
            throw DataWriteError.changeRefused(table: table, kind: step.rowKind, reason: rowNotFoundReason)
        }
        logger.error(
            "Lookup on '\(table, privacy: .private(mask: .hash))' found \(rows.count, privacy: .public) rows, expected \(lookup.rowCount, privacy: .public)"
        )
        let reason: String
        if lookup.rowCount == 0 {
            // A lookup that expects no row is an insert checking its key is free.
            reason = String(localized: "A row with this key already exists, so the insert would not add one.")
        } else if rows.count < lookup.rowCount {
            reason = rowNotFoundReason
        } else {
            reason = String(localized: "Other rows hold exactly the same values, so the change cannot reach this row alone.")
        }
        throw DataWriteError.changeRefused(table: table, kind: step.rowKind, reason: reason)
    }

    // The row may have moved between the lookup and the write, or another row may now hold its old values, so a save
    // again could reach a row nobody edited.
    private static func confirmLanded(
        _ check: ParameterizedStatement,
        for step: DataWriteStep,
        on driver: DatabaseDriver
    ) async throws {
        guard try await !fetch(check, on: driver).rows.isEmpty else { return }
        let table = step.tableName ?? ""
        logger.error("Check on '\(table, privacy: .private(mask: .hash))' found the row unchanged after the write")
        throw DataWriteError.changeRefused(
            table: table,
            kind: step.rowKind,
            reason: String(localized: "A row still holds the values the change was made on. Refresh the table before saving again.")
        )
    }

    private static var rowNotFoundReason: String {
        String(localized: "No row holds the values it was loaded with. Another client may have changed or deleted it.")
    }

    private static func fetch(_ statement: ParameterizedStatement, on driver: DatabaseDriver) async throws -> QueryResult {
        statement.parameters.isEmpty
            ? try await driver.execute(query: statement.sql)
            : try await driver.executeParameterized(query: statement.sql, parameters: statement.parameters)
    }

    private static func verify(
        _ step: DataWriteStep,
        rowsAffected: Int,
        owner: WriteTransactionOwner,
        countsAreMeaningful: Bool,
        holdsKeyedUpdates: Bool
    ) throws {
        // A row inserted between a lookup without a pin and its write can still be reached, and a real count shows it.
        guard let expected = step.expectedRowCount ?? step.lookup?.rowCount else { return }
        let table = step.tableName ?? ""

        if KeyedWriteVerification.exceedsExpectation(rowsAffected: rowsAffected, expected: expected) {
            logger.error(
                "Statement on '\(table, privacy: .private(mask: .hash))' affected \(rowsAffected, privacy: .public) rows, expected at most \(expected, privacy: .public)"
            )
            throw tooManyRowsError(owner: owner, table: table, expected: expected, actual: rowsAffected)
        }

        guard countsAreMeaningful, rowsAffected < expected else { return }
        if step.refusesSharedKey, !step.matchesRowsWithoutKey {
            logger.error(
                "Keyed statement on '\(table, privacy: .private(mask: .hash))' affected \(rowsAffected, privacy: .public) rows, expected \(expected, privacy: .public)"
            )
            throw DataWriteError.keyNoLongerMatchesOneRow(table: table, expected: expected, actual: rowsAffected)
        }
        if holdsKeyedUpdates, step.rowKind == .update, !step.matchesRowsWithoutKey {
            logger.error(
                "Keyed update on '\(table, privacy: .private(mask: .hash))' matched \(rowsAffected, privacy: .public) rows, expected \(expected, privacy: .public)"
            )
            throw DataWriteError.changeRefused(
                table: table,
                kind: .update,
                reason: String(
                    localized: "No row took the change. Another client may have changed or deleted it, or a security policy or trigger skipped it."
                )
            )
        }
        guard step.matchesRowsWithoutKey else { return }
        logger.error(
            "Keyless statement on '\(table, privacy: .private(mask: .hash))' affected \(rowsAffected, privacy: .public) rows, expected \(expected, privacy: .public)"
        )
        throw DataWriteError.rowsNoLongerMatch(table: table, expected: expected, actual: rowsAffected)
    }

    /// Three different things to tell the user, one per owner: the app took the statement back, the
    /// engine cannot, or it is pending in a transaction only the user can end.
    private static func tooManyRowsError(
        owner: WriteTransactionOwner,
        table: String,
        expected: Int,
        actual: Int
    ) -> DataWriteError {
        switch owner {
        case .app, .held:
            return .tooManyRowsAffected(table: table, expected: expected, actual: actual)
        case .session:
            return .tooManyRowsAffectedInSessionTransaction(table: table, expected: expected, actual: actual)
        case .none:
            return .tooManyRowsAffectedUnrecoverable(table: table, expected: expected, actual: actual)
        }
    }
}
