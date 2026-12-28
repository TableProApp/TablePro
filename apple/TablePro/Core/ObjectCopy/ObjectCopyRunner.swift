//
//  ObjectCopyRunner.swift
//  TablePro
//
//  Runs a plan: the database, then the DDL, then the rows.
//
//  Authorization happens once for the whole copy through `ExecutionGate`, and
//  every statement stays inside that call so the task-local receipt is bound
//  for all of them. Asking twice, once for the DDL and once for the rows, would
//  put two confirmations in front of one action the user already approved.
//
//  Cancellation is cooperative between batches: a driver already blocked in a C
//  call cannot be interrupted, so a cancelled run stops at the next batch
//  boundary and reports what it had already written.
//

import Foundation
import os
import TableProPluginKit

internal struct ObjectCopyObjectOutcome: Identifiable, Sendable {
    internal let selection: ObjectCopySelection
    internal let rowsCopied: Int
    internal let error: String?
    internal var warnings: [String] = []

    internal var id: String { selection.id }
    internal var succeeded: Bool { error == nil }
}

internal struct ObjectCopyRunResult: Sendable {
    internal let outcomes: [ObjectCopyObjectOutcome]
    internal let rowsCopied: Int
    internal let cancelled: Bool
    internal let createdDatabase: String?

    // The copy ran on a connection whose session already held a transaction, so what it wrote is
    // pending inside it and only the user can commit or roll it back. It reaches the target through
    // `withMetadataDriver`, which is a pooled connection of its own on most engines and the
    // connection's own session driver on the engines that opt out of pooling.
    internal let pendingInSessionTransaction: Bool

    internal init(
        outcomes: [ObjectCopyObjectOutcome],
        rowsCopied: Int,
        cancelled: Bool,
        createdDatabase: String?,
        pendingInSessionTransaction: Bool = false
    ) {
        self.outcomes = outcomes
        self.rowsCopied = rowsCopied
        self.cancelled = cancelled
        self.createdDatabase = createdDatabase
        self.pendingInSessionTransaction = pendingInSessionTransaction
    }

    // Counted by object rather than by outcome. A table copied with its structure and its rows
    // produces one outcome for each phase, and reporting "2 objects" for one table is how a
    // summary comes to overstate what the run did.
    internal var failedCount: Int {
        Set(outcomes.filter { $0.error != nil }.map(\.id)).count
    }

    internal var succeededCount: Int {
        let failed = Set(outcomes.filter { $0.error != nil }.map(\.id))
        return Set(outcomes.filter(\.succeeded).map(\.id)).subtracting(failed).count
    }

    internal var firstError: String? { outcomes.compactMap(\.error).first }

    internal var warnings: [String] { outcomes.flatMap(\.warnings) }

    // Every failure, each with an identity of its own.
    //
    // One object fails once per phase it reaches, so a table whose `CREATE` failed under Skip and
    // Continue fails again in the data phase with "relation does not exist", and both outcomes
    // carry the selection's id. Listed by that id a SwiftUI `ForEach` saw a duplicate identifier
    // and dropped one of the two messages the user needs. The position is what tells them apart,
    // which is also the order they happened in.
    internal var failures: [ObjectCopyFailure] {
        outcomes.enumerated()
            .filter { $0.element.error != nil }
            .map { ObjectCopyFailure(id: $0.offset, outcome: $0.element) }
    }
}

internal struct ObjectCopyFailure: Identifiable, Sendable {
    internal let id: Int
    internal let outcome: ObjectCopyObjectOutcome
}

@MainActor
internal struct ObjectCopyRunner {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ObjectCopyRunner")

    private let manager: any ScopedMetadataProviding
    private let gate: ExecutionGate

    internal init(
        manager: any ScopedMetadataProviding = DatabaseManager.shared,
        gate: ExecutionGate = ExecutionGateProvider.shared
    ) {
        self.manager = manager
        self.gate = gate
    }

    // Who owns the transaction this phase's statements run inside, asked of the target driver
    // inside the same lease that runs them so nothing can open one between the answer and the
    // first statement.
    //
    // The copy reaches its target through `withMetadataDriver`, which is a pooled connection of its
    // own on most engines and the connection's own session driver on the engines that opt out of
    // pooling (DuckDB, PGlite). On those the session can already hold the user's transaction, and a
    // `BEGIN` of the copy's own aborts it on DuckDB while a `COMMIT` of its own commits their
    // pending work. `DataWriteExecutor`, `DatabaseManager+Principals` and
    // `StructureRebuildPlanRunner` ask the same question for the same reason.
    nonisolated private static func transactionOwner(of driver: DatabaseDriver) async -> WriteTransactionOwner {
        // `.automatic`: a pooled lease is closed while idle, which would roll a held copy back after it reported success.
        WriteTransactionOwner.resolve(
            supportsTransactions: driver.supportsTransactions,
            sessionState: await driver.shieldedSessionTransactionState(),
            commitMode: .automatic
        )
    }

    internal func run(_ plan: ObjectCopyPlan, progress: ObjectCopyProgress) async throws -> ObjectCopyRunResult {
        let request = plan.request
        progress.setTotalRows(plan.estimatedRowTotal)

        let activity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiated, .idleSystemSleepDisabled, .suddenTerminationDisabled],
            reason: "Copying database objects"
        )
        defer { ProcessInfo.processInfo.endActivity(activity) }

        // A row filter is the user's text, read from a source that may be at Read-Only: it meets the gate as a Run would.
        try await ReadOnlyReadGate.authorize(
            plan.dataSteps.filter(\.hasRowFilter).map(\.sourceQuery),
            connectionId: request.source.connectionId,
            databaseType: request.source.databaseType,
            gate: gate,
            operationDescription: String(localized: "Execute Query"),
            runsIn: request.source.scope
        )

        return try await gate.authorizing(authorizationRequest(for: plan)) {
            try await self.execute(plan, request: request, progress: progress)
        }
    }

    // MARK: - Phases

    private func execute(
        _ plan: ObjectCopyPlan,
        request: ObjectCopyRequest,
        progress: ObjectCopyProgress
    ) async throws -> ObjectCopyRunResult {
        var createdDatabase: String?
        if case .newDatabase(_, let name, let values) = request.destination {
            try await createDatabase(named: name, values: values, on: request.target.connectionId)
            createdDatabase = name
        }

        var outcomes: [ObjectCopyObjectOutcome] = []
        var cancelled = false
        var rowsCopied = 0
        var pendingInSessionTransaction = false
        // Tables whose structure went in, so an identity the copy created BY DEFAULT gets its ALWAYS back.
        var created: Set<String> = []

        func finished() -> ObjectCopyRunResult {
            ObjectCopyRunResult(
                outcomes: outcomes,
                rowsCopied: rowsCopied,
                cancelled: cancelled,
                createdDatabase: createdDatabase,
                pendingInSessionTransaction: pendingInSessionTransaction
            )
        }

        // Torn down before anything is built, and children first, so a foreign key is gone before
        // the table it points at and a trigger before the table that owns it. One parent-first
        // pass had every DROP rejected by the constraint below it.
        //
        // Both phases run under one `withMetadataDriver` call, in a transaction or with foreign
        // key checks off. Split across two calls, a Stop between them or a failing first CREATE
        // left every later object dropped with nothing put back.
        //
        // A structure phase that stopped skips the rows but not the repairs: Oracle commits each CREATE, so a table made
        // BY DEFAULT ON NULL to take an ALWAYS identity's keys would keep BY DEFAULT.
        var interrupted = false
        if !(plan.schemaStatements + plan.cleanupStatements + plan.creationStatements).isEmpty {
            let result = try await runStructure(plan, request: request, progress: progress)
            outcomes += result.outcomes
            created = result.createdTables
            cancelled = cancelled || result.cancelled
            pendingInSessionTransaction = pendingInSessionTransaction || result.joinedSessionTransaction
            interrupted = result.stopped
        }

        // Every table the copy will append to is emptied before any of them is filled, children
        // first. Clearing each one immediately before its own rows meant the first parent DELETE
        // met child rows that were still there, and a cascading key took rows out of tables the
        // user had not selected.
        //
        // A run that promises a rollback empties them inside the data phase's own transaction
        // instead, because a DELETE that has already committed cannot be taken back by anything
        // that fails afterwards. Only a run that promises nothing clears here.
        var uncleared: Set<String> = []
        if !cancelled, !interrupted, !plan.clearGroups.isEmpty, !plan.clearsInsideDataTransaction {
            let result = try await runDDL(plan.clearGroups, request: request, progress: progress)
            let failures = result.outcomes.filter { $0.error != nil }
            outcomes += failures
            // A table that kept its own rows would get the source's on top of them.
            uncleared = Set(failures.map(\.id))
            cancelled = cancelled || result.cancelled
            pendingInSessionTransaction = pendingInSessionTransaction || result.joinedSessionTransaction
            interrupted = result.stopped
        }

        // Under Skip and continue a table whose own CREATE failed gets no rows, restart or trigger: the server may
        // have refused it for a table it already holds under that name, which nobody chose to write to.
        let uncreated = plan.uncreatedTables(created: created)
        var restartedWithRows = false
        if !cancelled, !interrupted, request.content.includesData {
            let dataOutcomes = try await runData(
                plan, skipping: uncleared.union(uncreated), request: request, progress: progress
            )
            outcomes += dataOutcomes.outcomes
            cancelled = cancelled || dataOutcomes.cancelled
            rowsCopied = dataOutcomes.rowsCopied
            pendingInSessionTransaction = pendingInSessionTransaction || dataOutcomes.joinedSessionTransaction
            interrupted = dataOutcomes.stopped
            restartedWithRows = dataOutcomes.restartedIdentities
        }

        // A trigger fires on the rows the copy writes, so it goes in once they are in. Installed
        // with the rest of the DDL, duplicating a database with an audit trigger produced a
        // second audit row for every row copied.
        //
        // Once the structure is in place the restarts run however the rows ended: a table that kept
        // copied keys still needs its identity moved past them, and Oracle's ALWAYS given back where
        // the copy wrote BY DEFAULT. A table the rows never reached keeps its sequence, unless the
        // copy created it BY DEFAULT. Triggers and materialized views are new objects rather than a
        // repair, so they wait for a run that finished. A Stop during the last server-side copy
        // leaves the rows committed and no later table to notice it.
        let stopped = cancelled || progress.isCancelled || Task.isCancelled
        // Left out, the definitions make the run a stopped one, as the phase would have reported.
        cancelled = cancelled || (stopped && !plan.afterDataDefinitionGroups.isEmpty)
        let finishingInterrupted = stopped || interrupted
        let kept = Set(outcomes.filter { $0.rowsCopied > 0 }.map(\.id))
        let restarts = restartedWithRows ? [] : plan.restartGroups(
            for: finishingInterrupted
                ? plan.dataSteps.filter {
                    kept.contains($0.id) || (!$0.createStatements.isEmpty && created.contains($0.id))
                }
                : plan.dataSteps.filter { !uncreated.contains($0.id) }
        )
        // The repairs run past a Stop, also one pressed while they run, since the rows they repair are in.
        var repairFailed = false
        if !restarts.isEmpty {
            // Off the stopped task, so the lease and each statement are not refused as cancelled. A lease that
            // fails here is reported beside what the rows already did, which a retry has to know.
            let runner = self
            do {
                let result = try await Task {
                    try await runner.runDDL(restarts, request: request, progress: progress, finishingInterrupted: true)
                }.value
                outcomes += result.outcomes
                pendingInSessionTransaction = pendingInSessionTransaction || result.joinedSessionTransaction
                repairFailed = result.outcomes.contains { $0.error != nil }
            } catch {
                Self.logger.error("Finishing a stopped copy failed: \(error.publicLogShape, privacy: .public)")
                outcomes += restarts.map {
                    ObjectCopyObjectOutcome(selection: $0.selection, rowsCopied: 0, error: error.localizedDescription)
                }
                return finished()
            }
        }
        // Every repair is tried, but a failed one still stops the definitions unless the run skips failures.
        let stopsAtRepair = repairFailed && request.errorHandling != .skipAndContinue
        let finishes = !finishingInterrupted && !stopsAtRepair
        let orphaned = Set(plan.triggers(onTables: uncreated).map(\.id))
        let afterData = finishes ? plan.afterDataDefinitionGroups.filter { !orphaned.contains($0.selection.id) } : []
        // Failed rather than left unreported, so a trigger whose DROP ran is not counted as copied.
        if finishes {
            outcomes += plan.definitionSteps.filter { orphaned.contains($0.id) }.map {
                ObjectCopyObjectOutcome(selection: $0.selection, rowsCopied: 0, error: Self.tableNotCreated)
            }
        }
        if !afterData.isEmpty {
            let result = try await runDDL(afterData, request: request, progress: progress)
            outcomes += result.outcomes
            cancelled = cancelled || result.cancelled
            pendingInSessionTransaction = pendingInSessionTransaction || result.joinedSessionTransaction
        }

        return finished()
    }

    private func createDatabase(named name: String, values: [String: String], on connectionId: UUID) async throws {
        let scope = DatabaseScope(connectionId: connectionId, database: "", schema: nil)
        try await manager.withMetadataDriver(scope: scope) { driver in
            try await driver.createDatabase(CreateDatabaseRequest(name: name, values: values))
        }
    }

    // MARK: - Structure

    private struct DDLResult {
        var outcomes: [ObjectCopyObjectOutcome] = []
        var cancelled = false
        // True when the run must not go on to the rows, because the tables they need are missing.
        var stopped = false
        // True when the phase ran inside a transaction the session already held.
        var joinedSessionTransaction = false
        // Tables whose CREATE ran, whatever their group's later statements did. A DROP alone puts none here.
        var createdTables: Set<String> = []
        // A creation setting would not go back, so the session is closed once the phase's transaction has ended.
        var unsettledSession = false
    }

    // Every drop and every create, in one scoped call, wrapped where the engine allows it.
    //
    // A replacement is destructive only in the moment between its DROP and its CREATE, so the two
    // have to be one unit as far as the engine can make them: a transaction where DDL is
    // transactional and the run promises a rollback, and otherwise at least one connection lease
    // with foreign key checks off so the ordering cannot fail half way.
    private func runStructure(
        _ plan: ObjectCopyPlan,
        request: ObjectCopyRequest,
        progress: ObjectCopyProgress
    ) async throws -> DDLResult {
        let tableGroups = plan.cleanupGroups + plan.tableCreationGroups
        let definitionGroups = plan.definitionCreationGroups
        let errorHandling = request.errorHandling
        let scope = request.target.scope
        let hasCleanup = !plan.cleanupGroups.isEmpty
        let schemaStatements = plan.schemaStatements
        // A MySQL DROP refuses a table another references, and a CREATE a key to a table not there
        // yet, which a cycle always has. Past a replacement, a key to a table outside the copy keeps
        // the checks, so it still fails when that table is missing.
        let dropsTables = plan.cleanupGroups.contains { !$0.statements.isEmpty }
        let relaxesKeys = tableGroups.contains { !$0.statements.isEmpty } && (dropsTables || plan.keysInside.created)
        let pinsSession = plan.isStructureReadPinned && VerbatimTransferScopes.isSameEngine(
            source: request.source.databaseType, target: request.target.databaseType
        )
        let family = TransactionEngineFamily.of(request.target.databaseType)

        return try await manager.withMetadataDriver(scope: scope) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            // The other two settings keep what ran, and PostgreSQL commits an aborted transaction as a ROLLBACK.
            let transaction = try await AppWriteTransaction.begin(
                on: .plugin(plugin, host: driver),
                commitMode: .automatic,
                wraps: hasCleanup && errorHandling == .stopAndRollback && plugin.supportsTransactionalDDL,
                isStopped: { progress.isCancelled }
            )
            let owner = transaction.owner
            let usesTransaction = transaction.isOpen
            let committingEach = usesTransaction ? nil : Self.standaloneFamily(family, owner: owner)

            var result: DDLResult
            do {
                result = try await ForeignKeyRelaxation.run(
                    on: plugin, when: relaxesKeys && !usesTransaction && owner != .session
                ) { _ in
                    try await Self.executeTableDDL(
                        schemaStatements: schemaStatements,
                        groups: tableGroups,
                        on: plugin,
                        pinsSession: pinsSession,
                        errorHandling: errorHandling,
                        committingEach: committingEach,
                        progress: progress
                    )
                }
            } catch {
                // The pool never ends a transaction, so the next lease would inherit an aborted one.
                throw await transaction.rollback().error(after: error)
            }
            // Outside the write scope, because a routine or trigger records the session's
            // `sql_mode`: it gets its own creation settings, or else the target's.
            if !result.stopped {
                let definitions = await Self.execute(
                    definitionGroups, on: plugin, errorHandling: errorHandling, committingEach: committingEach,
                    progress: progress
                )
                result.outcomes += definitions.outcomes
                result.cancelled = definitions.cancelled
                result.stopped = definitions.stopped
                result.unsettledSession = result.unsettledSession || definitions.unsettledSession
            }
            result.joinedSessionTransaction = owner == .session

            let ended = await transaction.finish(keeping: !result.stopped)
            await Self.closeIfUnsettled(result.unsettledSession, on: driver, after: ended.outcome)
            guard usesTransaction else { return result }
            return try Self.settled(result, by: ended)
        }
    }

    // What a phase that wrapped its work in a transaction reports once it ended.
    nonisolated private static func settled(_ result: DDLResult, by ended: WriteTransactionEnding) throws -> DDLResult {
        var result = result
        switch ended.outcome {
        case .committed:
            return result
        case .rolledBack:
            if ended.wasStopped {
                result.cancelled = true
                result.stopped = true
            } else if !result.stopped {
                throw ended.failure ?? CancellationError()
            }
            return Self.withoutSuccesses(result)
        case .stillOpen, .unconfirmed:
            throw WriteTransactionOutcomeError(outcome: ended.outcome, underlying: ended.failure)
        }
    }

    // A pooled connection still holding a creation setting would hand it to the next lease's objects.
    nonisolated private static func closeIfUnsettled(
        _ unsettled: Bool,
        on driver: DatabaseDriver,
        after ending: WriteTransactionOutcome?
    ) async {
        guard unsettled else { return }
        logger.error("A copy session keeps a creation setting it could not put back, so the session is closed")
        await driver.closingUnsettledSession(after: ending)
    }

    // What is left of a phase whose transaction was rolled back: the failures, and nothing else.
    //
    // Each object appended its own outcome as it ran, so a phase that stopped on the eighth table
    // carried seven successes into a result the rollback had already undone. The summary then
    // reported seven objects copied over a target where nothing was written.
    nonisolated private static func withoutSuccesses(_ result: DDLResult) -> DDLResult {
        var rolled = result
        rolled.outcomes = result.outcomes.filter { $0.error != nil }
        rolled.createdTables = []
        return rolled
    }

    // The schemas, drops and tables, under the target's write scope on a same-engine copy: a
    // `CREATE TABLE` read from the source can carry a default, such as MySQL's `'0000-00-00'`, that
    // the target session's own mode refuses. The scope never outlives this lease.
    nonisolated private static func executeTableDDL(
        schemaStatements: [SyncStatement],
        groups: [ObjectCopyStatementGroup],
        on driver: any PluginDatabaseDriver,
        pinsSession: Bool,
        errorHandling: ImportErrorHandling,
        committingEach family: TransactionEngineFamily?,
        progress: ObjectCopyProgress
    ) async throws -> DDLResult {
        let writesAnything = !schemaStatements.isEmpty || groups.contains { !$0.statements.isEmpty }
        let scopes = pinsSession && writesAnything
            ? await VerbatimTransferScopes.open(writing: SessionScopeHandle(driver))
            : nil
        do {
            // Ahead of everything, and it throws rather than being attributed to an object: no
            // table, view or routine can be created if the schema naming it is not there, so
            // carrying on would report every one of them as its own failure for one cause.
            for statement in schemaStatements {
                try await executeStatement(statement.sql, on: driver, committingEach: family)
            }
            let result = await execute(
                groups, on: driver, errorHandling: errorHandling, committingEach: family, progress: progress
            )
            await scopes?.close()
            return result
        } catch {
            await scopes?.close()
            throw error
        }
    }

    // nil inside the phase's own transaction; otherwise a statement the session keeps pending is committed on its own.
    nonisolated private static func executeStatement(
        _ sql: String,
        on driver: any PluginDatabaseDriver,
        committingEach family: TransactionEngineFamily?
    ) async throws {
        guard let family else {
            _ = try await driver.execute(query: sql)
            return
        }
        _ = try await AppDefinitionCommit.run(on: driver, family: family, refusesOpenTransaction: false) {
            try await driver.execute(query: sql)
        }
    }

    // A phase that joined a transaction the session already held leaves it to its owner, as its result reports.
    nonisolated private static func standaloneFamily(
        _ family: TransactionEngineFamily,
        owner: WriteTransactionOwner
    ) -> TransactionEngineFamily? {
        owner == .session ? nil : family
    }

    nonisolated private static func execute(
        _ groups: [ObjectCopyStatementGroup],
        on driver: any PluginDatabaseDriver,
        errorHandling: ImportErrorHandling,
        committingEach family: TransactionEngineFamily?,
        progress: ObjectCopyProgress,
        honorsStop: Bool = true
    ) async -> DDLResult {
        var result = DDLResult()
        for group in groups where !group.statements.isEmpty {
            if honorsStop, progress.isCancelled || Task.isCancelled {
                result.cancelled = true
                result.stopped = true
                break
            }
            progress.startObject(group.selection.qualifiedName)
            let opened = await openSettings(of: group, on: driver)
            do {
                for (index, statement) in group.statements.enumerated() {
                    try await executeStatement(statement.sql, on: driver, committingEach: family)
                    if index == group.createsTableAt { result.createdTables.insert(group.selection.id) }
                }
                if opened, let failure = await closeSettings(of: group, on: driver) {
                    // Every object after it would be stored with the source's settings.
                    result.outcomes.append(ObjectCopyObjectOutcome(
                        selection: group.selection, rowsCopied: 0, error: settingsNotRestored(failure)
                    ))
                    result.unsettledSession = true
                    result.stopped = true
                    break
                }
                result.outcomes.append(ObjectCopyObjectOutcome(
                    selection: group.selection, rowsCopied: 0, error: nil
                ))
            } catch {
                if opened, let failure = await closeSettings(of: group, on: driver) {
                    result.outcomes.append(ObjectCopyObjectOutcome(
                        selection: group.selection, rowsCopied: 0, error: settingsNotRestored(failure)
                    ))
                    result.unsettledSession = true
                    result.stopped = true
                    break
                }
                logger.error(
                    "Copy DDL failed for \(group.selection.qualifiedName, privacy: .private(mask: .hash)): \(error.publicLogShape, privacy: .public)"
                )
                result.outcomes.append(ObjectCopyObjectOutcome(
                    selection: group.selection, rowsCopied: 0, error: error.localizedDescription
                ))
                guard errorHandling == .skipAndContinue else {
                    result.stopped = true
                    break
                }
            }
        }
        return result
    }

    // True once any opening statement ran, so the closing puts back what it changed. One that fails
    // leaves the object to be created under the session's own settings, as it was before these.
    nonisolated private static func openSettings(
        of group: ObjectCopyStatementGroup,
        on driver: any PluginDatabaseDriver
    ) async -> Bool {
        var ranAny = false
        for statement in group.opening {
            do {
                _ = try await driver.execute(query: statement.sql)
                ranAny = true
            } catch {
                logger.warning(
                    "Creation settings for \(group.selection.qualifiedName, privacy: .private(mask: .hash)) were not applied: \(error.publicLogShape, privacy: .public)"
                )
                break
            }
        }
        return ranAny
    }

    // Each statement shielded like a rollback: the connection goes back to the pool after this
    // lease, and a setting left behind would apply to whatever leases it next. Answers the first
    // statement that failed.
    nonisolated private static func closeSettings(
        of group: ObjectCopyStatementGroup,
        on driver: any PluginDatabaseDriver
    ) async -> (any Error)? {
        var firstFailure: (any Error)?
        for statement in group.closing {
            do {
                try await TaskCancellationShield.run {
                    _ = try await driver.execute(query: statement.sql, context: .hostCleanup)
                }
            } catch {
                logger.error(
                    "Restoring settings after \(group.selection.qualifiedName, privacy: .private(mask: .hash)) failed: \(error.publicLogShape, privacy: .public)"
                )
                firstFailure = firstFailure ?? error
            }
        }
        return firstFailure
    }

    nonisolated private static func settingsNotRestored(_ failure: any Error) -> String {
        String(
            format: String(
                localized: "The session's settings could not be put back after this object, so TablePro closed the connection and stopped the copy: %@"
            ),
            failure.localizedDescription
        )
    }

    // `finishingInterrupted`: the rows already stopped, so every group runs, past a Stop and past a failed one.
    private func runDDL(
        _ groups: [ObjectCopyStatementGroup],
        request: ObjectCopyRequest,
        progress: ObjectCopyProgress,
        finishingInterrupted: Bool = false
    ) async throws -> DDLResult {
        let runnable = groups.filter { !$0.statements.isEmpty }
        guard !runnable.isEmpty else { return DDLResult() }

        let errorHandling = finishingInterrupted ? .skipAndContinue : request.errorHandling
        let family = TransactionEngineFamily.of(request.target.databaseType)
        return try await manager.withMetadataDriver(scope: request.target.scope) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            let owner = await Self.transactionOwner(of: driver)
            var result = await Self.execute(
                runnable, on: plugin, errorHandling: errorHandling,
                committingEach: Self.standaloneFamily(family, owner: owner), progress: progress,
                honorsStop: !finishingInterrupted
            )
            result.joinedSessionTransaction = owner == .session
            await Self.closeIfUnsettled(result.unsettledSession, on: driver, after: nil)
            return result
        }
    }

    // MARK: - Data

    private struct DataResult {
        var outcomes: [ObjectCopyObjectOutcome] = []
        var cancelled = false
        var stopped = false
        // True when the rows went into a transaction the session already held.
        var joinedSessionTransaction = false
        // True when the identity restarts ran inside the rows' transaction, so they are not run again after it.
        var restartedIdentities = false
        // Every row written, a stopped or failed table's included. A rollback takes the count back
        // with the rows; a target that opened no transaction keeps both, and leaving them out
        // would send a retry over them.
        var rowsCopied = 0

        mutating func recordCopy(
            of step: ObjectCopyTableStep,
            inserted: Int,
            rowCut: Int? = nil,
            unreadableValues: Int = 0
        ) {
            rowsCopied += inserted
            let cut = rowCut.map { [StreamRowCutWarning.text(table: step.selection.qualifiedName, limit: $0)] } ?? []
            outcomes.append(ObjectCopyObjectOutcome(
                selection: step.selection,
                rowsCopied: inserted,
                error: nil,
                warnings: cut + Self.unreadableTextWarnings(unreadableValues, in: step)
            ))
        }

        private static func unreadableTextWarnings(_ count: Int, in step: ObjectCopyTableStep) -> [String] {
            count > 0 ? [UnreadableTextTally.warning(count: count, table: step.selection.qualifiedName)] : []
        }

        // A stop mid-stream is the user stopping, not the copy failing, and the two produce different notifications.
        mutating func recordStop(
            of step: ObjectCopyTableStep,
            inserted: Int,
            unreadableValues: Int = 0,
            progress: ObjectCopyProgress
        ) {
            cancelled = true
            stopped = true
            if inserted > 0 { recordCopy(of: step, inserted: inserted, unreadableValues: unreadableValues) }
            progress.setRowsForCurrentObject(0, completedBefore: rowsCopied)
        }

        // False when the run stops here. A rollback that takes the written rows back rebuilds the outcome without the warning.
        mutating func recordFailure(
            of step: ObjectCopyTableStep,
            _ error: any Error,
            errorHandling: ImportErrorHandling,
            progress: ObjectCopyProgress
        ) -> Bool {
            ObjectCopyRunner.logger.error(
                "Copy rows failed for \(step.qualifiedTargetName, privacy: .private(mask: .hash)): \(error.publicLogShape, privacy: .public)"
            )
            let partial = error as? ObjectCopyRowCopier.PartialFailure
            let written = partial?.written ?? 0
            rowsCopied += written
            progress.setRowsForCurrentObject(0, completedBefore: rowsCopied)
            outcomes.append(ObjectCopyObjectOutcome(
                selection: step.selection,
                rowsCopied: written,
                error: error.localizedDescription,
                warnings: Self.unreadableTextWarnings(partial?.unreadableValues ?? 0, in: step)
            ))
            guard errorHandling == .skipAndContinue else {
                stopped = true
                return false
            }
            return true
        }
    }

    private func runData(
        _ plan: ObjectCopyPlan,
        skipping uncleared: Set<String>,
        request: ObjectCopyRequest,
        progress: ObjectCopyProgress
    ) async throws -> DataResult {
        guard plan.dataRunsInOneTransaction else {
            let steps = plan.dataSteps.filter { !uncleared.contains($0.id) }
            return await runIndependentTables(steps, request: request, progress: progress)
        }
        return try await runInOneTransaction(plan, request: request, progress: progress)
    }

    // One driver for the whole lease: the pool takes it back only once the transaction and `IDENTITY_INSERT` have ended.
    private func withRowTarget<T: Sendable>(
        _ scope: DatabaseScope,
        _ body: @Sendable @escaping (DatabaseDriver, IdentityInsertSession) async throws -> T
    ) async throws -> T {
        try await manager.withMetadataDriver(scope: scope, workload: .bulk) { driver in
            try await IdentityInsertSession.withSession(on: driver) { try await body(driver, $0) }
        }
    }

    // Every clear and every row, in one transaction on the target.
    //
    // Emptying a table is reversible only while the transaction that emptied it is still open, so
    // the clears cannot run in a phase of their own once the run has promised a rollback. They
    // still all run before any table is filled, which is what keeps a cascading foreign key from
    // taking rows out of a table the user never selected.
    //
    // The rows relax the target's checks only here, where a failure takes every one of them back:
    // committed table by table, a cycle's first table would keep rows pointing at a second that
    // then failed.
    private func runInOneTransaction(
        _ plan: ObjectCopyPlan,
        request: ObjectCopyRequest,
        progress: ObjectCopyProgress
    ) async throws -> DataResult {
        let manager = self.manager
        let emptying = plan.emptying
        let clearGroups = plan.clearGroups
        let steps = plan.dataSteps
        let sourceType = request.source.databaseType
        let targetType = request.target.databaseType
        let sourceScope = request.source.scope
        let sourceIsReadOnly = ExecutionGateProvider.runsAtReadOnly(request.source.connectionId)
        let errorHandling = request.errorHandling
        let relaxesRows = plan.keysInside.rows
        let restartGroups = plan.identityRestartGroups

        // A lease this phase cannot take is a run-level failure with no object to pin it on, and
        // it is thrown for the same reason the DDL phases throw it: swallowed into a stopped
        // result it left the sheet reporting a copy that did nothing and saying nothing about why.
        return try await withRowTarget(request.target.scope) { targetDriver, identityInsert in
            guard let targetPlugin = CompareMetadataService.pluginDriver(from: targetDriver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            let transaction = try await AppWriteTransaction.begin(
                on: .plugin(targetPlugin, host: targetDriver),
                commitMode: .automatic,
                isStopped: { progress.isCancelled },
                onEnd: { identityInsert.record($0) }
            )
            let owner = transaction.owner
            let usesTransaction = transaction.isOpen

            var result = DataResult()
            result.joinedSessionTransaction = owner == .session
            // Checks stay on for the clears: a table outside the copy that references a cleared one
            // keeps its own ON DELETE rule, and MySQL cannot prove no other database holds one.
            // In this phase's own transaction or the session's, so a clear never commits on its own. A key is set to
            // NULL only in this phase's own, where a rollback puts it back.
            let unlinks = usesTransaction ? emptying?.unlinks ?? [] : []
            let cleared = await Self.execute(
                unlinks + clearGroups, on: targetPlugin, errorHandling: errorHandling, committingEach: nil, progress: progress
            )
            result.outcomes += cleared.outcomes.filter { $0.error != nil }
            result.cancelled = cleared.cancelled
            result.stopped = cleared.stopped
            var sessionIsUnsettled = cleared.unsettledSession

            var emptiedKeys: RelaxedForeignKeys?
            if !result.stopped, usesTransaction, !relaxesRows, let checks = emptying?.keyChecks {
                do {
                    emptiedKeys = try await RelaxedForeignKeys.open(
                        checks, on: targetDriver, isStopped: { progress.isCancelled || Task.isCancelled }
                    )
                } catch {
                    let ended = await transaction.rollback()
                    await Self.closeIfUnsettled(true, on: targetDriver, after: ended.outcome)
                    throw ended.error(after: error)
                }
            }
            if !result.stopped {
                // Every table here was just created, so the checks cost nothing yet. One the account
                // may not run, such as a SELECT on a write-only login, keeps the target's checks on.
                let checkable = usesTransaction && relaxesRows
                    ? await Self.keyChecksRun(steps, on: targetPlugin)
                    : false
                try await ForeignKeyRelaxation.run(on: targetPlugin, when: checkable) { relaxed in
                    let copied = await Self.stream(
                        steps,
                        from: sourceScope,
                        into: targetPlugin,
                        manager: manager,
                        sourceType: sourceType,
                        targetType: targetType,
                        sourceIsReadOnly: sourceIsReadOnly,
                        identityInsert: identityInsert,
                        errorHandling: errorHandling,
                        progress: progress
                    )
                    result.outcomes += copied.outcomes
                    result.cancelled = result.cancelled || copied.cancelled
                    result.stopped = copied.stopped
                    result.rowsCopied = copied.rowsCopied
                    // A row read while the source was changing, or one the source already broke,
                    // fails here rather than committing past keys nothing checks again.
                    if relaxed, !result.stopped {
                        await Self.checkKeys(of: steps, on: targetPlugin, into: &result, progress: progress)
                    }
                }
            }
            if let emptiedKeys {
                if !result.stopped {
                    await Self.settle(emptiedKeys, of: steps, into: &result, progress: progress)
                }
                if await !emptiedKeys.close() { sessionIsUnsettled = true }
            }
            // Where DDL is transactional the restarts run before the commit, so one the account may not run takes the
            // rows back with it rather than leaving copied keys ahead of the sequence. PostgreSQL's setval outlives a
            // rollback, but it only moves a sequence forward, so a rolled-back run leaves a gap, never a collision.
            if usesTransaction, targetPlugin.supportsTransactionalDDL, !restartGroups.isEmpty {
                result.restartedIdentities = true
                if !result.stopped {
                    let restarted = await Self.execute(
                        restartGroups, on: targetPlugin, errorHandling: errorHandling, committingEach: nil,
                        progress: progress
                    )
                    result.outcomes += restarted.outcomes.filter { $0.error != nil }
                    result.cancelled = result.cancelled || restarted.cancelled
                    result.stopped = restarted.stopped
                }
            }

            let ended = await transaction.finish(keeping: !result.stopped)
            await Self.closeIfUnsettled(sessionIsUnsettled, on: targetDriver, after: ended.outcome)
            guard usesTransaction else { return result }
            switch ended.outcome {
            case .committed:
                return result
            case .rolledBack:
                if ended.wasStopped {
                    result.cancelled = true
                    result.stopped = true
                } else if !result.stopped {
                    // A commit the server refused took the clears with it.
                    throw ended.failure ?? CancellationError()
                }
            case .stillOpen, .unconfirmed:
                throw WriteTransactionOutcomeError(outcome: ended.outcome, underlying: ended.failure)
            }
            // Nothing may be reported as copied that the rollback took back, and no such table as
            // done. A table the engine keeps through a ROLLBACK still holds its rows, and leaving
            // them out would send a retry over them.
            let kept = Set(steps.filter { !$0.rollsBack }.map(\.id))
            result.outcomes = result.outcomes.compactMap { outcome in
                if kept.contains(outcome.id) { return outcome }
                guard let error = outcome.error else { return nil }
                return ObjectCopyObjectOutcome(selection: outcome.selection, rowsCopied: 0, error: error)
            }
            result.rowsCopied = result.outcomes.filter { kept.contains($0.id) }.reduce(0) { $0 + $1.rowsCopied }
            return result
        }
    }

    // Every table streamed into a target driver the caller already holds, so one transaction can
    // span all of them. The source is leased per table, because only the target's lease has to
    // outlive the loop.
    nonisolated private static func stream(
        _ steps: [ObjectCopyTableStep],
        from sourceScope: DatabaseScope,
        into targetPlugin: any PluginDatabaseDriver,
        manager: any ScopedMetadataProviding,
        sourceType: DatabaseType,
        targetType: DatabaseType,
        sourceIsReadOnly: Bool,
        identityInsert: IdentityInsertSession,
        errorHandling: ImportErrorHandling,
        progress: ObjectCopyProgress
    ) async -> DataResult {
        var result = DataResult()
        for step in steps {
            if progress.isCancelled || Task.isCancelled {
                result.cancelled = true
                result.stopped = true
                break
            }
            progress.startObject(step.qualifiedTargetName)
            let copier = ObjectCopyRowCopier(
                step: step, sourceDatabaseType: sourceType, targetDatabaseType: targetType
            )
            let completedBefore = result.rowsCopied
            do {
                let outcome = try await manager.withMetadataDriver(
                    scope: sourceScope, workload: .bulk
                ) { sourceDriver in
                    guard let sourcePlugin = CompareMetadataService.pluginDriver(from: sourceDriver) else {
                        throw ObjectCopyError.refused(noSourceDriver)
                    }
                    let readContext = sourceDriver.readOnlyRunContext(safeModeIsReadOnly: sourceIsReadOnly)
                    return try await BulkReadTimeout.lifted(on: [sourceDriver]) {
                        try await copier.copy(
                            from: sourcePlugin, to: targetPlugin, readContext: readContext, identityInsert: identityInsert
                        ) { rows in
                            progress.setRowsForCurrentObject(rows, completedBefore: completedBefore)
                        }
                    }
                }
                guard !outcome.cancelled else {
                    result.recordStop(
                        of: step, inserted: outcome.inserted, unreadableValues: outcome.unreadableValues, progress: progress
                    )
                    break
                }
                result.recordCopy(
                    of: step, inserted: outcome.inserted, rowCut: outcome.rowCut, unreadableValues: outcome.unreadableValues
                )
            } catch is CancellationError {
                result.recordStop(of: step, inserted: 0, progress: progress)
                break
            } catch {
                guard result.recordFailure(of: step, error, errorHandling: errorHandling, progress: progress) else { break }
            }
        }
        return result
    }

    // Each batch commits as it is written, so a failure keeps what ran before it, and the target's
    // checks stay on: past a stop or a skipped failure a child's parent rows can be missing. Both
    // scopes are open at once, which the planner has already established is safe: two scopes on
    // one connection are refused unless both route to the pool.
    private func runIndependentTables(
        _ steps: [ObjectCopyTableStep],
        request: ObjectCopyRequest,
        progress: ObjectCopyProgress
    ) async -> DataResult {
        var result = DataResult()
        let targetType = request.target.databaseType

        for step in steps {
            if progress.isCancelled || Task.isCancelled {
                result.cancelled = true
                result.stopped = true
                break
            }
            progress.startObject(step.qualifiedTargetName)

            do {
                let copied = try await copyRows(
                    step,
                    request: request,
                    targetType: targetType,
                    completedBefore: result.rowsCopied,
                    progress: progress
                )
                let outcome = copied.outcome
                result.joinedSessionTransaction =
                    result.joinedSessionTransaction || copied.joinedSessionTransaction
                guard !outcome.cancelled else {
                    result.recordStop(
                        of: step, inserted: outcome.inserted, unreadableValues: outcome.unreadableValues, progress: progress
                    )
                    break
                }
                result.recordCopy(
                    of: step, inserted: outcome.inserted, rowCut: outcome.rowCut, unreadableValues: outcome.unreadableValues
                )
            } catch is CancellationError {
                result.recordStop(of: step, inserted: 0, progress: progress)
                break
            } catch {
                guard result.recordFailure(
                    of: step, error, errorHandling: request.errorHandling, progress: progress
                ) else { break }
            }
        }
        return result
    }

    // One table's rows, and whether they went into a transaction the session already held.
    private struct CopiedRows: Sendable {
        let outcome: ObjectCopyRowCopier.Outcome
        let joinedSessionTransaction: Bool
    }

    private func copyRows(
        _ step: ObjectCopyTableStep,
        request: ObjectCopyRequest,
        targetType: DatabaseType,
        completedBefore: Int,
        progress: ObjectCopyProgress
    ) async throws -> CopiedRows {
        let sourceScope = request.source.scope
        let targetScope = request.target.scope
        let sourceIsReadOnly = ExecutionGateProvider.runsAtReadOnly(request.source.connectionId)
        let copier = ObjectCopyRowCopier(
            step: step, sourceDatabaseType: request.source.databaseType, targetDatabaseType: targetType
        )
        let family = TransactionEngineFamily.of(targetType)

        // The injected manager on both sides. Reaching for the singleton on the target bypassed
        // the caller's own connections and routing, which is the whole point of injecting one.
        let manager = self.manager
        // Target first, as `runInOneTransaction` takes them: two copies taking the two leases in
        // opposite orders could each hold the one the other waits for.
        return try await withRowTarget(targetScope) { targetDriver, identityInsert in
            guard let targetPlugin = CompareMetadataService.pluginDriver(from: targetDriver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            let owner = await Self.transactionOwner(of: targetDriver)
            let committingEach = Self.standaloneFamily(family, owner: owner)
            // A Teradata ANSI session keeps every batch pending, and a Stop during a later INSERT aborts all of them.
            let afterBatch: (@Sendable () async throws -> Void)? = committingEach.map { family in
                { @Sendable in try await Self.commitRows(on: targetPlugin, host: targetDriver, committingEach: family) }
            }
            let copied: CopiedRows
            do {
                copied = try await manager.withMetadataDriver(
                    scope: sourceScope, workload: .bulk
                ) { sourceDriver in
                    guard let sourcePlugin = CompareMetadataService.pluginDriver(from: sourceDriver) else {
                        throw ObjectCopyError.refused(Self.noSourceDriver)
                    }
                    let readContext = sourceDriver.readOnlyRunContext(safeModeIsReadOnly: sourceIsReadOnly)
                    let outcome = try await BulkReadTimeout.lifted(on: [sourceDriver]) {
                        try await copier.copy(
                            from: sourcePlugin, to: targetPlugin, readContext: readContext,
                            identityInsert: identityInsert, afterBatch: afterBatch
                        ) { rows in
                            progress.setRowsForCurrentObject(rows, completedBefore: completedBefore)
                        }
                    }
                    return CopiedRows(outcome: outcome, joinedSessionTransaction: owner == .session)
                }
            } catch {
                // A failed table keeps the rows written before the failure, as it reports them.
                do {
                    try await Self.commitRows(on: targetPlugin, host: targetDriver, committingEach: committingEach)
                } catch let commitError {
                    Self.logger.error("Committing the rows before a copy failure failed: \(commitError.publicLogShape, privacy: .public)")
                    let partial = error as? ObjectCopyRowCopier.PartialFailure
                    throw ObjectCopyRowCopier.PartialFailure(
                        written: partial?.written ?? 0,
                        unreadableValues: partial?.unreadableValues ?? 0,
                        underlying: ObjectCopyError.refused(
                            "\(error.localizedDescription)\n\n\(commitError.localizedDescription)"
                        )
                    )
                }
                throw error
            }
            try await Self.commitRows(on: targetPlugin, host: targetDriver, committingEach: committingEach)
            return copied
        }
    }

    // A commit that fails is rolled back: a pooled connection would otherwise carry the rows into its next lease.
    nonisolated private static func commitRows(
        on plugin: any PluginDatabaseDriver,
        host: DatabaseDriver,
        committingEach family: TransactionEngineFamily?
    ) async throws {
        guard let family else { return }
        do {
            try await AppDefinitionCommit.commitIfOpen(on: plugin, family: family)
        } catch {
            do {
                try await TaskCancellationShield.run { try await plugin.rollbackTransaction() }
            } catch let rollbackError {
                logger.error("Rolling back after a failed commit failed: \(rollbackError.publicLogShape, privacy: .public)")
                _ = await host.closeIfPooled()
            }
            throw error
        }
    }

    nonisolated private static func keyChecksRun(
        _ steps: [ObjectCopyTableStep],
        on driver: any PluginDatabaseDriver
    ) async -> Bool {
        for check in steps.flatMap({ $0.keyChecks ?? [] }) {
            do {
                _ = try await driver.execute(query: check.sql)
            } catch {
                logger.warning(
                    "Copying with foreign key checks on, \(check.constraint, privacy: .private(mask: .hash)) cannot be checked: \(error.publicLogShape, privacy: .public)"
                )
                return false
            }
        }
        return true
    }

    // Stops at the first key that fails, since the rollback that follows takes back every table.
    nonisolated private static func checkKeys(
        of steps: [ObjectCopyTableStep],
        on driver: any PluginDatabaseDriver,
        into result: inout DataResult,
        progress: ObjectCopyProgress
    ) async {
        for step in steps {
            for check in step.keyChecks ?? [] {
                if progress.isCancelled || Task.isCancelled {
                    result.cancelled = true
                    result.stopped = true
                    return
                }
                let failure: String
                do {
                    guard let broken = try await ForeignKeyRelaxation.brokenRows(check, on: driver), broken > 0
                    else { continue }
                    failure = BrokenForeignKeyError(
                        table: step.qualifiedTargetName, constraint: check.constraint
                    ).localizedDescription
                } catch {
                    failure = error.localizedDescription
                }
                result.outcomes.append(ObjectCopyObjectOutcome(selection: step.selection, rowsCopied: 0, error: failure))
                result.stopped = true
                return
            }
        }
    }

    nonisolated private static func settle(
        _ keys: RelaxedForeignKeys,
        of steps: [ObjectCopyTableStep],
        into result: inout DataResult,
        progress: ObjectCopyProgress
    ) async {
        do {
            try await keys.settle { if progress.isCancelled || Task.isCancelled { throw CancellationError() } }
        } catch {
            result.stopped = true
            guard !progress.isCancelled, !Task.isCancelled else {
                result.cancelled = true
                return
            }
            let table = (error as? BrokenForeignKeyError)?.table
            guard let step = steps.first(where: { $0.targetTable == table }) ?? steps.last else { return }
            result.outcomes.append(ObjectCopyObjectOutcome(
                selection: step.selection, rowsCopied: 0, error: error.localizedDescription
            ))
        }
    }

    // MARK: - Authorization

    private func authorizationRequest(for plan: ObjectCopyPlan) -> OperationRequest {
        let request = plan.request
        return OperationRequest(
            connectionId: request.target.connectionId,
            databaseType: request.target.databaseType,
            sql: Self.digest(of: plan),
            kind: plan.ddlStatements.isEmpty ? .importData : .schemaMutation,
            caller: .userInterface,
            capabilities: [.mayWrite, .mayRunDestructive, .mayRunMultiStatement, .confirmationPreCleared],
            operationDescription: String.localizedStringWithFormat(
                String(localized: "Copy %1$lld objects to %2$@"),
                plan.tableSteps.count + plan.definitionSteps.count,
                request.target.qualifiedDescription
            )
        )
    }

    nonisolated private static func digest(of plan: ObjectCopyPlan) -> String {
        let script = plan.scriptText
        guard (script as NSString).length > digestCharacterLimit else { return script }
        return (script as NSString).substring(to: digestCharacterLimit)
    }

    nonisolated private static let digestCharacterLimit = 10_000
    nonisolated private static let noSourceDriver = String(localized: "The source driver cannot stream rows.")
    nonisolated private static let noTargetDriver = String(localized: "The target driver cannot be written to.")
    nonisolated private static let tableNotCreated = String(
        localized: "Its table could not be created, so this trigger was left out."
    )
}
