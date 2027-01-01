//
//  StructureEditingSession+Apply.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar
import TableProUIModels

/// What happened when a tab was asked to apply its staged structure edits.
///
/// The distinction that matters is `allowsClose`. A close offers Save because the tab holds staged
/// ALTERs; if the save did not put them in the database, closing destroys them, so every way of not
/// applying them has to stand the close down rather than report success.
internal enum StructureSaveOutcome: Equatable {
    /// Nothing was staged. The close may proceed: there is no work to lose.
    case nothingToApply
    case applied
    /// Safe Mode refused the write, or the user cancelled at the execution gate's confirmation. The
    /// edits are still staged.
    case refused
    case failed(String)

    internal var allowsClose: Bool {
        switch self {
        case .nothingToApply, .applied: true
        case .refused, .failed: false
        }
    }
}

internal extension GatedOperationFailure {
    var outcome: StructureSaveOutcome {
        switch self {
        case .cancelledByUser, .refused: .refused
        case .failed(let message): .failed(message)
        }
    }
}

internal extension StructureEditingSession {
    /// Applies this tab's staged ALTERs, with no mounted view required.
    ///
    /// This is deliberately not on `TableStructureView`. `hasUnsavedWork` reads the session, so a
    /// tab that is merely open, or open on its Data view, can raise the unsaved-changes prompt; the
    /// save it offers used to dispatch through `coordinator.structureActions`, a weak slot only the
    /// mounted structure view ever fills. Answering Save from anywhere else ran nothing, reported
    /// success, and closed the tab over the work.
    func applyStagedChanges(coordinator: MainContentCoordinator?) async -> StructureSaveOutcome {
        editor.commitPendingEdits()
        /// Asked before Safe Mode, so a tab with nothing staged is never refused. `.refused` stands
        /// the close down, and refusing a save that had no work to do would leave the user unable to
        /// close the tab through Save at all.
        let changes = changeManager.getChangesArray()
        guard !changes.isEmpty || !changeManager.stagedTriggers.isEmpty else { return .nothingToApply }

        /// A save that is already running holds the tab until it ends. On MongoDB that includes the
        /// check that reads the documents, which can take as long as the query timeout, and a second
        /// press would otherwise start the same save again behind it.
        guard !isApplying, !changeManager.isHeldForSave else { return .refused }

        /// Asked before Safe Mode and before the gate's confirmation, because an incomplete row is
        /// not a change the user meant to make. Without this a foreign key added and never filled
        /// in reached DDL generation as `ADD CONSTRAINT "" FOREIGN KEY () REFERENCES "" ()`, which
        /// SQLite refused as an unsupported operation and MySQL sent to the server as a syntax
        /// error. `canCommit` and the messages behind it already existed and nothing read them.
        ///
        /// Save stays enabled and explains, rather than going grey. A disabled Save with no reason
        /// beside it leaves the user hunting for which of several staged rows is wrong, and there
        /// is nowhere in the bottom bar to put the explanation; the sheet names every problem at
        /// once.
        guard changeManager.canCommit else {
            AlertHelper.showError(
                title: String(localized: "Some Changes Are Incomplete"),
                message: changeManager.validationSummary,
                window: coordinator?.contentWindow
            )
            return .refused
        }

        let liveSafeModeLevel = coordinator?.safeModeLevel ?? connection.safeModeLevel
        guard !liveSafeModeLevel.blocksAllWrites else {
            AlertHelper.showError(
                title: String(localized: "Safe Mode Is Read-Only"),
                message: String(
                    localized: "Cannot save schema changes: TablePro's Safe Mode is set to read-only for this connection."
                ),
                window: coordinator?.contentWindow
            )
            return .refused
        }

        /// Taken before the first suspension and held until the save ends, so a second press is
        /// refused before it can start the same save again, and no edit can land between the
        /// statements being composed and the staged edits being cleared. The edits a save clears
        /// are the ones it held, and only while they are still exactly those.
        guard let hold = changeManager.holdForSave() else { return .refused }
        isApplying = true
        let saved: (StructureSaveOutcome, AlterFailure?) = hold.changes.isEmpty
            ? (.applied, nil)
            : await saveHeldChanges(hold.changes, coordinator: coordinator)
        var outcome = saved.0
        let alterFailure = saved.1
        var unappliedTriggers = hold.triggers
        var triggerFailure: TriggerSaveFailure?
        if outcome == .applied, !hold.triggers.isEmpty {
            let result = await applyStagedTriggers(hold.triggers)
            unappliedTriggers = result.unapplied
            triggerFailure = result.failure
        }
        // Written means something reached the database, so the staged edits it wrote are cleared and the table read again.
        let triggersWrote = unappliedTriggers.count < hold.triggers.count || triggerFailure?.droppedDefinition != nil
        let written = outcome == .applied && (!hold.changes.isEmpty || triggersWrote)
        let cleared = changeManager.releaseHold(hold, written: written, keepingTriggers: unappliedTriggers)
        if let alterFailure {
            await settle(alterFailure, coordinator: coordinator)
        }
        isApplying = false
        if let triggerFailure {
            present(triggerFailure, coordinator: coordinator)
            outcome = triggerFailure.failure.outcome
        }
        guard written else { return outcome }
        guard cleared else {
            Self.logger.fault("A structure save landed over staged edits it did not write; they stay staged")
            return .refused
        }
        adoptWrittenTableComment(from: hold.changes)
        adoptWrittenTableOptions(from: hold.changes)
        coordinator?.followColumnChanges(hold.changes, table: tableName, schema: schemaName, database: databaseName)
        markEveryTabStale()
        hasLoaded = false
        lastAppliedAt = Date()
        markApplied()
        return outcome
    }

    // A trigger that failed, after the ones before it were written; it and the ones after it stay staged.
    struct TriggerSaveFailure {
        let failure: GatedOperationFailure
        let startedAt: ContinuousClock.Instant
        // The trigger is gone and its old definition could not be put back; Show Details holds it to copy.
        var droppedDefinition: String?
    }

    private func present(_ triggerFailure: TriggerSaveFailure, coordinator: MainContentCoordinator?) {
        guard let dropped = triggerFailure.droppedDefinition, let reason = triggerFailure.failure.message else {
            present(triggerFailure.failure, startedAt: triggerFailure.startedAt, coordinator: coordinator)
            return
        }
        report(.failed(reason: reason), startedAt: triggerFailure.startedAt, coordinator: coordinator)
        AlertHelper.showError(
            ErrorPresentation(title: String(localized: "Couldn't Apply Changes"), message: reason, details: dropped).losingData(),
            window: coordinator?.contentWindow
        )
    }

    // Each trigger runs through its own engine strategy (one transaction, or drop then create with the
    // original put back), in the order it was staged, and the first one that fails stops the rest.
    func applyStagedTriggers(
        _ triggers: [StagedTriggerChange]
    ) async -> (unapplied: [StagedTriggerChange], failure: TriggerSaveFailure?) {
        var remaining = triggers
        while let trigger = remaining.first {
            let startedAt = ContinuousClock.Instant.now
            do {
                switch trigger.kind {
                case .create:
                    try await TriggerEditing.apply(
                        scope: scope, connection: connection, tableName: tableName, sql: trigger.sql,
                        isEdit: false, originalName: nil, originalDefinition: nil, gate: executionGate
                    )
                case .edit(let originalName, let originalDefinition):
                    try await TriggerEditing.apply(
                        scope: scope, connection: connection, tableName: tableName, sql: trigger.sql,
                        isEdit: true, originalName: originalName, originalDefinition: originalDefinition,
                        gate: executionGate
                    )
                case .drop:
                    try await TriggerEditing.drop(
                        scope: scope, connection: connection, tableName: tableName, name: trigger.name, gate: executionGate
                    )
                }
            } catch {
                var failure = TriggerSaveFailure(failure: GatedOperationFailure(error), startedAt: startedAt)
                // The edit dropped the trigger and could not put it back, so what is left to stage is a create.
                if let dropped = (error as? TriggerEditingError)?.droppedDefinition {
                    failure.droppedDefinition = dropped
                    remaining[0] = StagedTriggerChange(id: trigger.id, name: trigger.name, kind: .create, sql: trigger.sql)
                }
                // The trigger is on the server, so it is read again and not sent once more.
                if (error as? TriggerEditingError)?.savedTheTrigger == true { remaining.removeFirst() }
                return (remaining, failure)
            }
            remaining.removeFirst()
        }
        return ([], nil)
    }

    // A failed save that may have written; its error waits for the table to be read again.
    private struct AlterFailure {
        let failure: GatedOperationFailure
        let startedAt: ContinuousClock.Instant
    }

    // Runs with the hold released and the save still marked running, so nothing saves against the old baseline.
    private func settle(_ alterFailure: AlterFailure, coordinator: MainContentCoordinator?) async {
        let rebased = await rebaseAfterFailedSave()
        present(
            alterFailure.failure,
            note: rebased ? Self.partlyAppliedNote : nil,
            startedAt: alterFailure.startedAt,
            coordinator: coordinator
        )
    }

    private static var partlyAppliedNote: String {
        String(
            localized: """
                Some of these changes were applied before the save failed. The table was read again, \
                and only the changes that were not applied are still staged.
                """
        )
    }

    private func saveHeldChanges(
        _ changes: [SchemaChange],
        coordinator: MainContentCoordinator?
    ) async -> (StructureSaveOutcome, AlterFailure?) {
        let planStart = ContinuousClock.Instant.now
        let plan: StructureSavePlan
        do {
            plan = try await stagedSavePlan(for: changes)
        } catch {
            report(.failed(reason: error.localizedDescription), startedAt: planStart, coordinator: coordinator)
            AlertHelper.showError(
                error,
                title: String(localized: "Couldn't Apply Changes"),
                window: coordinator?.contentWindow
            )
            return (.failed(error.localizedDescription), nil)
        }

        switch plan {
        case .rebuild(let prepared):
            /// An engine that cannot express this save as `ALTER` statements recreates the table
            /// instead, and a rebuild is never run from a Save press. It is shown in full, with what
            /// it cannot carry over, and confirmed before anything is dropped.
            ///
            /// The review sheet is that confirmation and shows the exact script, so the run it
            /// starts tells the gate it was confirmed rather than stacking the gate's own sheet over
            /// it for the same decision. The HIG's rule is one alert at a time.
            let outcome = presentRebuildReview(
                prepared, preparedFrom: changes, startedAt: planStart, coordinator: coordinator
            )
            return (outcome, nil)
        case .alter(let script):
            return await applyAlterStatements(script, coordinator: coordinator)
        }
    }

    /// The execution gate is the one confirmation an `ALTER` save gets. It shows the statements
    /// verbatim, applies the connection's Safe Mode level, and confirms a change that can lose data
    /// at every level because `SchemaStatementGenerator` marks those statements destructive. The
    /// editor used to ask first with a list of descriptions, which made one decision two dialogs,
    /// and three with Touch ID.
    private func applyAlterStatements(
        _ script: SchemaChangeScript,
        coordinator: MainContentCoordinator?
    ) async -> (StructureSaveOutcome, AlterFailure?) {
        let operationStart = ContinuousClock.Instant.now

        do {
            try await DatabaseManager.shared.executeSchemaChanges(
                script,
                databaseType: connection.type,
                scope: scope,
                gate: executionGate
            )
            report(.succeeded(OperationSummary()), startedAt: operationStart, coordinator: coordinator)
            return (.applied, nil)
        } catch {
            let failure = GatedOperationFailure(error)
            // A gate refusal and a driver's refusal both stop before the first statement.
            guard failure.reportsFailure, !(error is SchemaOperationRefusedError) else {
                present(failure, startedAt: operationStart, coordinator: coordinator)
                return (failure.outcome, nil)
            }
            return (failure.outcome, AlterFailure(failure: failure, startedAt: operationStart))
        }
    }

    private func present(
        _ failure: GatedOperationFailure,
        note: String? = nil,
        startedAt: ContinuousClock.Instant,
        coordinator: MainContentCoordinator?
    ) {
        guard let reason = failure.message else { return }
        let message = [reason, note].compactMap { $0 }.joined(separator: "\n\n")
        if failure.reportsFailure {
            report(.failed(reason: message), startedAt: startedAt, coordinator: coordinator)
        }
        AlertHelper.showError(
            title: String(localized: "Couldn't Apply Changes"),
            message: message,
            window: coordinator?.contentWindow
        )
    }

    /// Hands the rebuild script to the review sheet.
    ///
    /// Returns `.refused` because at this point nothing has run and the edits are still staged,
    /// which is exactly what a close has to be stood down for. The apply happens in the sheet's own
    /// action if the user confirms it there.
    private func presentRebuildReview(
        _ prepared: StructureRebuildPlanRunner.Prepared,
        preparedFrom changes: [SchemaChange],
        startedAt operationStart: ContinuousClock.Instant,
        coordinator: MainContentCoordinator?
    ) -> StructureSaveOutcome {
        guard let coordinator else { return .refused }
        coordinator.tableRebuildRequest = TableRebuildReviewRequest(
            tableName: prepared.tableName,
            scope: prepared.scope,
            plan: prepared.plan,
            added: prepared.added,
            action: TableRebuildReviewRequest.Action(
                title: String(localized: "Apply and Rebuild"),
                operationDescription: Self.applyOperationDescription,
                perform: { [weak coordinator] in
                    await self.runRebuild(
                        prepared, preparedFrom: changes, startedAt: operationStart, coordinator: coordinator
                    )
                }
            )
        )
        coordinator.activeSheet = .tableRebuildReview
        return .refused
    }

    private static var applyOperationDescription: String {
        String(localized: "Apply Schema Changes")
    }

    /// Runs a confirmed rebuild and does everything a save owes the rest of the app afterwards.
    ///
    /// The table was dropped and recreated, so the grid's rows, the query history and the saved
    /// column layout all describe a table that no longer exists in that form. The ordinary save
    /// path does not record history or clear a layout because an `ALTER` leaves both valid.
    ///
    /// The script was built from the edits staged when Save was pressed, and the sheet can stay up
    /// for as long as the user likes, so it runs only while those are still the staged edits, and
    /// holds them the way a save does until it ends.
    ///
    /// Only the review sheet's own button reaches this, so the gate is told the script was
    /// confirmed. Touch ID and the Read-Only refusal still apply.
    private func runRebuild(
        _ prepared: StructureRebuildPlanRunner.Prepared,
        preparedFrom changes: [SchemaChange],
        startedAt: ContinuousClock.Instant,
        coordinator: MainContentCoordinator?
    ) async {
        guard !isApplying, changeManager.getChangesArray() == changes, let hold = changeManager.holdForSave() else {
            AlertHelper.showError(
                title: String(localized: "Couldn't Apply Changes"),
                message: String(localized: "The staged changes were edited after this script was prepared. Save again to review the new script."),
                window: coordinator?.contentWindow
            )
            return
        }
        isApplying = true
        do {
            try await StructureRebuildPlanRunner.execute(
                prepared,
                databaseType: connection.type,
                operationDescription: Self.applyOperationDescription,
                isConfirmationPreCleared: true,
                gate: executionGate
            )
        } catch {
            changeManager.releaseHold(hold, written: false)
            isApplying = false
            let failure = GatedOperationFailure(error)
            if failure.reportsFailure {
                CatalogChangeService.post(
                    .changed(CatalogChange(connectionId: connection.id, database: prepared.scope.database, kinds: .tables))
                )
            }
            present(failure, startedAt: startedAt, coordinator: coordinator)
            return
        }

        await QueryHistoryManager.shared.record(
            QueryHistoryRecordRequest(
                query: prepared.scriptStatements
                    .map { $0.hasSuffix(";") ? $0 : $0 + ";" }
                    .joined(separator: "\n"),
                connectionId: prepared.scope.connectionId,
                databaseName: prepared.scope.database,
                databaseType: connection.type,
                source: .structureDDL,
                executionTime: 0,
                rowCount: -1,
                wasSuccessful: true
            )
        )

        // The review showed the rebuild script alone, so staged triggers wait for the next Save, which shows them.
        let cleared = changeManager.releaseHold(hold, written: true, keepingTriggers: hold.triggers)
        isApplying = false
        coordinator?.followColumnChanges(hold.changes, table: tableName, schema: schemaName, database: databaseName)
        if cleared {
            markEveryTabStale()
            hasLoaded = false
            lastAppliedAt = Date()
            markApplied()
        } else {
            Self.logger.fault("A table rebuild landed over staged edits it did not write; they stay staged")
        }
        if let clearTarget = coordinator?.selectedColumnLayoutClearTarget() {
            coordinator?.clearColumnLayout(clearTarget)
        }
        DatabaseManager.shared.reportTableDefinitionChange(table: prepared.tableName, in: prepared.scope)
        CatalogChangeService.post(
            .changed(CatalogChange(connectionId: connection.id, database: prepared.scope.database, kinds: .tables))
        )
        report(.succeeded(OperationSummary()), startedAt: startedAt, coordinator: coordinator)
    }

    /// Reported against this tab's own database, never the one the sidebar is browsing. A batch
    /// close applies tabs pointed at other databases, so ambient state names the wrong one.
    private func report(
        _ outcome: OperationOutcome,
        startedAt: ContinuousClock.Instant,
        coordinator: MainContentCoordinator?
    ) {
        OperationCompletionReporter.shared.report(
            OperationCompletion(
                kind: .schemaChange,
                owner: .connection(connection.id),
                connectionId: connection.id,
                connectionName: connection.name,
                databaseName: databaseName,
                elapsed: startedAt.duration(to: .now),
                outcome: outcome
            )
        )
    }
}
