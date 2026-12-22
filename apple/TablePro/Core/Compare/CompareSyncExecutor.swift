//
//  CompareSyncExecutor.swift
//  TablePro
//
//  Applies a generated sync script to the target connection.
//  Authorization happens once for the whole run through ExecutionGate, and the
//  statement loop stays inside that call so the task-local receipt remains bound
//  for every statement. Cancellation is cooperative between statements: a driver
//  already blocked in a C call cannot be interrupted.
//

import CryptoKit
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

internal enum CompareSyncMode: String, Codable, Hashable, Sendable, CaseIterable {
    case structure
    case data

    internal var displayName: String {
        switch self {
        case .structure: return String(localized: "Structure")
        case .data: return String(localized: "Data")
        }
    }
}

internal struct CompareSyncExecutionSettings {
    internal var errorHandling: ImportErrorHandling = .stopAndRollback
    internal var wrapInTransaction = true
    internal var allowedHazardStatementIds: Set<UUID> = []

    internal func canRun(_ statement: SyncStatement) -> Bool {
        guard statement.isRefusedByDefault else { return true }
        return allowedHazardStatementIds.contains(statement.id)
    }

    // A structure sync asks a different question from a data sync. Every engine here supports a
    // transaction over DML, but MySQL, MariaDB and Oracle commit implicitly on every DDL
    // statement, so wrapping a structure script in one produces a ROLLBACK that undoes nothing
    // while the run reports "The target is unchanged." `supportsTransactionalDDL` is the flag
    // that distinguishes them, and the driver already publishes it.
    internal func usesTransaction(for mode: CompareSyncMode, driver: any PluginDatabaseDriver) -> Bool {
        let supported = mode == .structure ? driver.supportsTransactionalDDL : driver.supportsTransactions
        return wrapInTransaction && supported && errorHandling != .skipAndContinue
    }
}

internal struct SyncStatementOutcome: Identifiable {
    internal let id: UUID
    internal let statement: SyncStatement
    internal let error: String?
    internal let wasSkipped: Bool

    // Whether the driver ran it, which is not the same as whether it was accepted: a statement that
    // changed more rows than it was built for has already changed them by the time it is refused.
    internal let didExecute: Bool

    // The connection went before the reply did, so the server may have run it or not.
    internal let effectUnknown: Bool

    internal init(
        id: UUID,
        statement: SyncStatement,
        error: String?,
        wasSkipped: Bool,
        didExecute: Bool = false,
        effectUnknown: Bool = false
    ) {
        self.id = id
        self.statement = statement
        self.error = error
        self.wasSkipped = wasSkipped
        self.didExecute = didExecute
        self.effectUnknown = effectUnknown
    }

    internal var succeeded: Bool {
        error == nil && !wasSkipped
    }
}

internal struct CompareSyncRunResult {
    internal let outcomes: [SyncStatementOutcome]
    internal let rolledBack: Bool
    internal let cancelled: Bool

    // Set when the statements ran but the transaction could not be committed, which leaves the
    // target in whatever state the engine decided rather than in either of the two the user
    // expects.
    internal let commitFailure: String?

    // A run that had to roll back and could not, so the target is in neither state the user expects.
    internal let rollbackFailure: String?

    // Tables whose storage cannot roll back, so a rolled-back run still left their rows written.
    internal let nonTransactionalObjects: [String]

    // Objects a statement whose reply was lost may have written: unwrapped, or in storage that cannot roll back.
    internal let unconfirmedObjects: [String]

    // Set when the run joined a transaction the session already held: that transaction's state once the run ended.
    internal let joinedSessionTransaction: PluginSessionTransactionState?

    // What became of the run's transaction; committed for a run nothing wrapped.
    internal let transactionOutcome: WriteTransactionOutcome

    internal init(
        outcomes: [SyncStatementOutcome],
        rolledBack: Bool,
        cancelled: Bool,
        commitFailure: String? = nil,
        rollbackFailure: String? = nil,
        nonTransactionalObjects: [String] = [],
        unconfirmedObjects: [String] = [],
        joinedSessionTransaction: PluginSessionTransactionState? = nil,
        transactionOutcome: WriteTransactionOutcome? = nil
    ) {
        self.outcomes = outcomes
        self.rolledBack = rolledBack
        self.cancelled = cancelled
        self.commitFailure = commitFailure
        self.rollbackFailure = rollbackFailure
        self.nonTransactionalObjects = nonTransactionalObjects
        self.unconfirmedObjects = unconfirmedObjects
        self.joinedSessionTransaction = joinedSessionTransaction
        self.transactionOutcome = transactionOutcome ?? (rolledBack ? .rolledBack : .committed)
    }

    internal var executedCount: Int {
        outcomes.filter { $0.succeeded }.count
    }

    // A statement the server ran though the driver reported it failed, as Oracle stores a unit with errors, counts too.
    internal var ranStatementCount: Int {
        outcomes.filter { $0.succeeded || $0.didExecute }.count
    }

    // What the target kept, refusals included, which is what says whether the target was written at all. A session
    // setting writes nothing, and a rollback takes back everything but a table whose storage cannot roll back.
    internal var writtenStatementCount: Int {
        outcomes.filter { outcome in
            outcome.didExecute && outcome.statement.sessionEffect == nil
                && (transactionOutcome != .rolledBack || nonTransactionalObjects.contains(outcome.statement.objectName))
        }.count
    }

    internal var failedCount: Int {
        outcomes.filter { $0.error != nil }.count
    }

    internal var heldBackCount: Int {
        outcomes.filter { $0.wasSkipped }.count
    }

    internal var isUnconfirmed: Bool {
        !unconfirmedObjects.isEmpty
    }

    internal var rollbackLeftWritesInPlace: Bool {
        rolledBack && !nonTransactionalObjects.isEmpty && writtenStatementCount > 0
    }
}

internal actor CompareSyncExecutor {
    private static let logger = Logger(subsystem: "com.TablePro", category: "CompareSyncExecutor")

    private let gate: ExecutionGate

    internal init(gate: ExecutionGate = ExecutionGateProvider.shared) {
        self.gate = gate
    }

    // `host` is the leased driver `driver` came from. The pool reads its status, so a session that keeps a setting is
    // closed through it.
    internal func apply(
        statements: [SyncStatement],
        mode: CompareSyncMode,
        settings: CompareSyncExecutionSettings,
        target: DatabaseEndpoint,
        driver: any PluginDatabaseDriver,
        host: DatabaseDriver,
        progress: Progress,
        nonTransactionalObjects: Set<String> = []
    ) async throws -> CompareSyncRunResult {
        let runnable = statements.filter { settings.canRun($0) }
        let heldBack = statements.filter { !settings.canRun($0) }

        guard !runnable.isEmpty else {
            return CompareSyncRunResult(
                outcomes: heldBack.map { SyncStatementOutcome(id: $0.id, statement: $0, error: nil, wasSkipped: true) },
                rolledBack: false,
                cancelled: false
            )
        }

        let request = OperationRequest(
            connectionId: target.connectionId,
            databaseType: target.databaseType,
            sql: Self.digest(
                of: runnable,
                databaseType: target.databaseType,
                grammar: SQLLexicalResolver.readings(
                    for: target.databaseType, session: driver.sessionLexicalState
                ).execution
            ),
            kind: Self.kind(for: mode, statements: runnable, databaseType: target.databaseType),
            caller: .userInterface,
            capabilities: [.mayWrite, .mayRunDestructive, .mayRunMultiStatement, .confirmationPreCleared],
            operationDescription: String(
                format: String(localized: "Apply %@ sync to %@"),
                mode.displayName, target.qualifiedDescription
            )
        )

        progress.totalUnitCount = Int64(runnable.count)
        progress.completedUnitCount = 0
        progress.isCancellable = true

        let activity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiated, .idleSystemSleepDisabled, .suddenTerminationDisabled],
            reason: "Applying database sync"
        )
        defer { ProcessInfo.processInfo.endActivity(activity) }

        return try await gate.authorizing(request) {
            try await self.run(
                runnable: runnable,
                heldBack: heldBack,
                mode: mode,
                settings: settings,
                driver: driver,
                host: host,
                progress: progress,
                nonTransactionalObjects: nonTransactionalObjects
            )
        }
    }

    private func run(
        runnable: [SyncStatement],
        heldBack: [SyncStatement],
        mode: CompareSyncMode,
        settings: CompareSyncExecutionSettings,
        driver: any PluginDatabaseDriver,
        host: DatabaseDriver,
        progress: Progress,
        nonTransactionalObjects: Set<String>
    ) async throws -> CompareSyncRunResult {
        let skipped = heldBack.map {
            SyncStatementOutcome(id: $0.id, statement: $0, error: nil, wasSkipped: true)
        }
        // `.automatic`: a pooled lease is closed while idle, which would roll a held run back after it reported success.
        let transaction: AppWriteTransaction
        do {
            transaction = try await AppWriteTransaction.begin(
                on: .plugin(driver, host: host),
                commitMode: .automatic,
                wraps: settings.usesTransaction(for: mode, driver: driver),
                isStopped: { progress.isCancelled }
            )
        } catch is CancellationError {
            // Stopped before the first statement: nothing ran, and a BEGIN that went out was rolled back.
            return CompareSyncRunResult(outcomes: skipped, rolledBack: false, cancelled: true)
        }
        let owner = transaction.owner
        let usesTransaction = transaction.isOpen
        // Unwrapped, a Teradata ANSI session keeps each statement pending, so each is committed as it runs.
        let committingEach: TransactionEngineFamily? = usesTransaction || owner == .session
            ? nil : TransactionEngineFamily.of(host.connection.type)

        var outcomes = skipped
        var openScopes: [(scope: String, closingSQL: String)] = []
        var completed: Int64 = 0
        var stopped = false
        var cancelled = false

        for statement in runnable {
            if progress.isCancelled || Task.isCancelled {
                cancelled = true
                break
            }
            var didExecute = false
            do {
                let result = try await Self.execute(statement, on: driver, committingEach: committingEach)
                didExecute = true
                try Self.verify(statement, rowsAffected: result.rowsAffected)
                // A scope is only closed once its closing statement has actually run. Dropping it
                // before the call left a failed close with nothing to retry it, and the connection
                // went back to the pool still holding the session state.
                switch statement.sessionEffect {
                case .opens(let scope, let closingSQL):
                    openScopes.append((scope, closingSQL))
                case .closes(let scope):
                    openScopes.removeAll { $0.scope == scope }
                case nil:
                    break
                }
                outcomes.append(SyncStatementOutcome(
                    id: statement.id, statement: statement, error: nil, wasSkipped: false, didExecute: true
                ))
            } catch {
                Self.logger.error("Sync statement failed: \(error.publicLogShape, privacy: .public)")
                // A driver can fail a statement the server already ran, and a lost connection leaves it unknown.
                let ran = didExecute || (error as? any PluginDriverError)?.statementRanOnServer == true
                let lostReply = !ran && (CommitOutcomeDiagnosis.isConnectionLoss(error) || host.hasLostConnection)
                outcomes.append(SyncStatementOutcome(
                    id: statement.id, statement: statement,
                    error: error.localizedDescription, wasSkipped: false, didExecute: ran, effectUnknown: lostReply
                ))
                if settings.errorHandling != .skipAndContinue {
                    stopped = true
                    break
                }
            }
            completed += 1
            if completed % Self.progressBatchSize == 0 || completed == Int64(runnable.count) {
                progress.completedUnitCount = completed
            }
        }
        progress.completedUnitCount = completed

        let stillOpen = await closeSessionScopes(openScopes, on: driver)

        var shouldRollback = cancelled || (stopped && settings.errorHandling == .stopAndRollback)
        // A Stop during the last statement or the scope closes meets no check in the loop.
        if !cancelled, progress.isCancelled || Task.isCancelled {
            cancelled = true
            shouldRollback = true
        }
        // The owner rolls back an aborted PostgreSQL transaction, which a COMMIT would answer with ROLLBACK and no error.
        let ended = await transaction.finish(keeping: !shouldRollback)
        if ended.wasStopped { cancelled = true }
        var commitFailure: String?
        var rollbackFailure: String?
        switch ended.outcome {
        case .committed:
            break
        case .rolledBack:
            if !shouldRollback, !ended.wasStopped, usesTransaction {
                commitFailure = ended.failure?.localizedDescription
            }
        case .stillOpen:
            if let failure = ended.failure {
                let text = WriteTransactionOutcomeError(outcome: .stillOpen, underlying: failure).localizedDescription
                if shouldRollback || ended.wasStopped { rollbackFailure = text } else { commitFailure = text }
            }
        case .unconfirmed:
            commitFailure = WriteTransactionOutcomeError(outcome: .unconfirmed, underlying: ended.failure).localizedDescription
        }
        var joined: PluginSessionTransactionState? = owner == .session
            ? await driver.sessionTransactionState()
            : nil
        var outcome = ended.outcome
        if case .closed(let loss) = await settleSessionScopes(stillOpen, on: driver, host: host, after: ended.outcome) {
            joined = nil
            if let loss, commitFailure == nil, rollbackFailure == nil {
                commitFailure = IdentityInsertSessionClosedError(loss: loss).localizedDescription
            }
            // Closing the session ended the transaction the run joined, with the rows in it.
            switch loss {
            case .rolledBack?: outcome = .rolledBack
            case .unconfirmed?: outcome = .unconfirmed
            case nil: break
            }
        }

        // Named from what ran, not from what the script mentioned: a table whose statements never
        // reached the target has nothing left in it to warn about.
        let written = Set(outcomes.filter { $0.didExecute }.map { $0.statement.objectName })
        // Inside the run's transaction a lost statement went with the connection, except where storage cannot roll back.
        let unknown = Set(outcomes.filter { $0.effectUnknown && $0.statement.sessionEffect == nil }
            .map { $0.statement.objectName })
        let unconfirmed = usesTransaction ? unknown.intersection(nonTransactionalObjects) : unknown
        return CompareSyncRunResult(
            outcomes: outcomes,
            rolledBack: outcome == .rolledBack,
            cancelled: cancelled,
            commitFailure: commitFailure,
            rollbackFailure: rollbackFailure,
            nonTransactionalObjects: nonTransactionalObjects.intersection(written).sorted(),
            unconfirmedObjects: unconfirmed.sorted(),
            joinedSessionTransaction: joined,
            transactionOutcome: outcome
        )
    }

    // `IDENTITY_INSERT` is not transactional and outlives the run on a pooled connection, so a scope a stopped run
    // opened is closed whatever stopped it. Shielded: a Stop cancels this task, and Dameng drops a statement a
    // cancelled task issues before sending it. Returns the ones that would not close, in the order they opened.
    private func closeSessionScopes(
        _ scopes: [(scope: String, closingSQL: String)],
        on driver: any PluginDatabaseDriver
    ) async -> [(scope: String, closingSQL: String)] {
        var stillOpen: [(scope: String, closingSQL: String)] = []
        for scope in scopes.reversed() {
            do {
                _ = try await TaskCancellationShield.run { try await driver.execute(query: scope.closingSQL) }
            } catch {
                Self.logger.error("Closing a sync session scope failed: \(error.publicLogShape, privacy: .public)")
                stillOpen.append(scope)
            }
        }
        return stillOpen.reversed()
    }

    // Tried once more after the run's transaction, since a failed one can refuse a SET that then goes through. A
    // session that keeps the setting is closed before another lease takes it.
    private func settleSessionScopes(
        _ scopes: [(scope: String, closingSQL: String)],
        on driver: any PluginDatabaseDriver,
        host: DatabaseDriver,
        after ending: WriteTransactionOutcome
    ) async -> IdentityInsertSession.Settlement {
        guard await !closeSessionScopes(scopes, on: driver).isEmpty else { return .open }
        Self.logger.error("A sync session keeps a setting its script opened, so the session is closed")
        return .closed(await host.closingUnsettledSession(after: ending))
    }

    // A Stop can land after the server took an opening SET and before its answer is read. Unshielded, the scope was
    // never recorded and nothing closed it.
    private static func execute(
        _ statement: SyncStatement,
        on driver: any PluginDatabaseDriver,
        committingEach family: TransactionEngineFamily?
    ) async throws -> PluginQueryResult {
        let sql = statement.sql
        let send: @Sendable () async throws -> PluginQueryResult = if case .opens = statement.sessionEffect {
            { try await TaskCancellationShield.run { try await driver.execute(query: sql) } }
        } else {
            { try await driver.execute(query: sql) }
        }
        guard let family else { return try await send() }
        return try await AppDefinitionCommit.run(on: driver, family: family, refusesOpenTransaction: false, body: send)
    }

    private static func verify(_ statement: SyncStatement, rowsAffected: Int) throws {
        guard let expected = statement.expectedRowCount,
              KeyedWriteVerification.exceedsExpectation(rowsAffected: rowsAffected, expected: expected) else { return }
        throw CompareSyncError.unsupportedOperation(
            String(
                format: String(localized: "This statement changed %1$d rows where at most %2$d was expected."),
                rowsAffected, expected
            )
        )
    }

    private static let progressBatchSize: Int64 = 25

    private static func kind(
        for mode: CompareSyncMode,
        statements: [SyncStatement],
        databaseType: DatabaseType
    ) -> OperationKind {
        guard mode == .data else { return .schemaMutation }
        return OperationKind.worst(of: statements.map { $0.sql }, databaseType: databaseType)
    }

    // The confirmation shows the start of the script, and the trailer names the whole of it: the
    // statement count and a hash of every statement, so two scripts that share their first ten
    // thousand characters are never recorded as the same run. Each statement is written the way the
    // saved script writes it, so the gate reads statements ended where they end.
    static func digest(
        of statements: [SyncStatement],
        databaseType: DatabaseType,
        grammar: SQLLexicalGrammar? = nil
    ) -> String {
        let scriptText = SQLScriptText(databaseType: databaseType, grammar: grammar ?? databaseType.lexicalGrammar)
        var digest = ""
        var length = 0
        for statement in statements {
            guard length < Self.digestCharacterLimit else { break }
            let text = scriptText.script([statement.sql])
            digest += text + "\n"
            length += (text as NSString).length + 1
        }
        let script = scriptText.script(statements.map(\.sql))
        let hash = SHA256.hash(data: Data(script.utf8)).map { String(format: "%02x", $0) }.joined()
        digest += "-- \(statements.count) statements, SHA-256 \(hash)\n"
        return digest
    }

    private static let digestCharacterLimit = 10_000
}
