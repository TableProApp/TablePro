import Combine
import Foundation
import os
import TableProPluginKit

extension DatabaseManager {
    typealias PrincipalSession = (
        driver: any DatabaseDriver,
        principals: any PluginDatabaseDriver & PluginPrincipalManagement
    )

    func principalDriver(
        for connectionId: UUID
    ) -> (any PluginDatabaseDriver & PluginPrincipalManagement)? {
        driver(for: connectionId)?.plugin as? any PluginDatabaseDriver & PluginPrincipalManagement
    }

    // Server scoped, so the turn leaves the session on the database it is on.
    private func withPrincipalTurn<T: Sendable>(
        connectionId: UUID,
        writes: Bool = false,
        _ body: @MainActor @Sendable @escaping (PrincipalSession) async throws -> T
    ) async throws -> T {
        try await withScopedDriver(
            scope: DatabaseScope(connectionId: connectionId, database: "", schema: nil),
            route: .sessionDriver,
            cancellation: writes ? .protectedWrite : .untracked,
            sessionWork: writes ? .app : .independent,
            readsOnly: !writes
        ) { driver in
            guard let principals = driver.plugin as? any PluginDatabaseDriver & PluginPrincipalManagement else {
                throw DatabaseError.unsupportedOperation
            }
            return try await body((driver, principals))
        }
    }

    // The list and where it was read come from one turn, so nothing moves the session between the two.
    func readPrincipalList(connectionId: UUID) async throws -> PrincipalListLoader.Snapshot {
        try await withPrincipalTurn(connectionId: connectionId) { session in
            let scope = try await PrincipalListScope.read(on: session.principals)
            return PrincipalListLoader.Snapshot(
                principals: try await session.principals.fetchPrincipals(),
                catalog: try await session.principals.fetchPrivilegeCatalog(),
                scope: scope,
                driver: session.principals
            )
        }
    }

    // Another tab can move the shared session between two turns, and nothing a read finds there belongs to the list.
    func readForPrincipalList<T: Sendable>(
        in scope: PrincipalListScope,
        connectionId: UUID,
        _ body: @MainActor @Sendable @escaping (any PluginDatabaseDriver & PluginPrincipalManagement) async throws -> T
    ) async throws -> T {
        try await withPrincipalTurn(connectionId: connectionId) { session in
            try await scope.verify(on: session.principals)
            return try await body(session.principals)
        }
    }

    // `fetchPrincipals` and `fetchGrants` also fill what a driver keeps for its `generate` methods, so the review is
    // generated from what was checked.
    func checkPrincipalState(
        _ expected: PrincipalBaseline,
        readingGrantsOf unloaded: Set<PluginPrincipalRef>,
        connectionId: UUID
    ) async throws -> (
        driver: any PluginDatabaseDriver & PluginPrincipalManagement,
        grants: [PluginPrincipalRef: [PluginGrantInfo]]
    ) {
        try await withPrincipalTurn(connectionId: connectionId) { session in
            try await Self.refuseIfSessionCannotTake(session.principals)
            return (session.principals, try await expected.check(on: session.principals, readingGrantsOf: unloaded))
        }
    }

    // First in the turn, since a reason such as IMPLICIT_TRANSACTIONS also holds the reads after it open.
    private static func refuseIfSessionCannotTake(
        _ principals: any PluginDatabaseDriver & PluginPrincipalManagement
    ) async throws {
        if let reason = try await principals.principalStatementsRefusal() {
            throw DatabaseError.queryFailed(reason)
        }
    }

    func executePrincipalChanges(
        _ review: PrincipalStatementGenerator.Review,
        databaseType: DatabaseType,
        connectionId: UUID,
        gate: any ExecutionGate = ExecutionGateProvider.shared
    ) async throws {
        guard !review.statements.isEmpty else { return }
        // An engine that cannot roll these back commits the session's open transaction before the first one runs.
        try await withPrincipalTurn(connectionId: connectionId) { session in
            try await Self.refuseIfSessionCannotTake(session.principals)
            if !session.principals.rollsBackPrincipalStatements,
               let notice = await session.driver.heldSessionTransactionState().openTransactionNotice {
                throw DatabaseError.queryFailed(notice)
            }
        }

        let kind: OperationKind = review.statements.contains(where: \.isDestructive)
            ? .destructiveQuery
            : .schemaMutation
        let authorization = await gate.authorize(
            OperationRequest(
                connectionId: connectionId,
                databaseType: databaseType,
                sql: review.statements.map(\.sql).joined(separator: "\n"),
                kind: kind,
                caller: .userInterface,
                capabilities: .interactiveUser,
                operationDescription: String(localized: "Apply User and Role Changes")
            )
        )
        if let denial = authorization.denialError { throw denial }

        try await withPrincipalTurn(connectionId: connectionId, writes: true) { session in
            try await Self.refuseIfSessionCannotTake(session.principals)
            // The wait for a person has no limit, so the server must still hold what the review was generated from.
            do {
                _ = try await review.baseline.check(on: session.principals)
            } catch let error where error is PrincipalReviewOutdatedError || error is PrincipalDatabaseMovedError {
                throw error
            } catch {
                throw PrincipalReviewUncheckedError(reason: error.localizedDescription)
            }

            let ran: (([String]) -> Void) = { statements in
                guard !statements.isEmpty else { return }
                CatalogChangeService.post(
                    CatalogEvent.statementsRan(connectionId: connectionId, statements: statements, databaseType: databaseType)
                )
            }
            do {
                try await self.runPrincipalSteps(
                    review.steps, masked: review.statements, on: session, connectionId: connectionId
                )
            } catch let error as PrincipalApplyError {
                // Without a rollback the statements before it stand, `DROP OWNED` among them.
                if error.disposition != .rolledBack {
                    ran(error.ran + (error.failed.map { [$0] } ?? []))
                }
                throw error
            }
            ran(review.statements.map(\.sql))
        }
    }

    private func runPrincipalSteps(
        _ steps: [PrincipalStatementGenerator.Step],
        masked: [SchemaStatement],
        on session: PrincipalSession,
        connectionId: UUID
    ) async throws {
        let driver = session.driver
        let statements = steps.flatMap(\.statements)
        // Joins a transaction the session holds: an app COMMIT, or MySQL's START TRANSACTION, would commit the user's work.
        let owner = WriteTransactionOwner.resolve(
            supportsTransactions: driver.supportsTransactions,
            sessionState: await driver.heldSessionTransactionState(),
            commitMode: .automatic
        )
        let useTransaction = owner.sendsBegin && owner.commitsAtEnd && session.principals.rollsBackPrincipalStatements
        if useTransaction {
            try await driver.beginTransaction(mode: .readWrite)
        }

        var appliedCount = 0
        do {
            for statement in statements {
                _ = try await driver.execute(query: statement.sql)
                appliedCount += 1
            }
            if useTransaction {
                try await driver.commitTransaction()
            }
        } catch {
            var disposition: PrincipalApplyError.Disposition = owner == .session
                ? .pendingInSessionTransaction
                : .applied
            if useTransaction {
                do {
                    try await driver.rollbackTransaction()
                    disposition = .rolledBack
                } catch {
                    Self.logger.error(
                        "Rollback failed after principal change error: \(error.localizedDescription)"
                    )
                }
            }
            let carriesPassword = statements[safe: appliedCount]?.carriesCredentials == true
            let mask = PrincipalPasswordMask(changes: steps.map(\.change), statements: statements, masked: masked)
            let shown = masked.map(\.sql)
            // A statement whose reply the connection lost may have run, so it is reported as such and never sent again.
            let lostReply = CommitOutcomeDiagnosis.isConnectionLoss(error) || driver.hasLostConnection
            throw PrincipalApplyError(
                disposition: disposition,
                reason: mask.reason(of: error, refusing: carriesPassword ? Self.change(at: appliedCount, in: steps)?.principal : nil),
                ran: Array(shown.prefix(appliedCount)),
                failed: shown[safe: appliedCount],
                failedMayHaveRun: lostReply && appliedCount < shown.count,
                notRun: Array(shown.dropFirst(appliedCount + 1))
            )
        }

        let databaseName = activeSessions[connectionId]?.resolvedBrowseDatabase ?? ""
        // Query history is stored unencrypted on disk. A CREATE USER / ALTER USER statement embeds
        // the plaintext password, so it is never recorded.
        let principalDatabaseType = activeSessions[connectionId]?.connection.type ?? DatabaseType(rawValue: "")
        for statement in statements where !statement.carriesCredentials {
            await historyRecorder.record(
                QueryHistoryRecordRequest(
                    query: statement.sql.hasSuffix(";") ? statement.sql : statement.sql + ";",
                    connectionId: connectionId,
                    databaseName: databaseName,
                    databaseType: principalDatabaseType,
                    source: .structureDDL,
                    executionTime: 0,
                    rowCount: -1,
                    wasSuccessful: true
                )
            )
        }

        await MainActor.run {
            AppCommands.shared.refreshPrincipals.send(connectionId)
        }
    }

    private static func change(at index: Int, in steps: [PrincipalStatementGenerator.Step]) -> PrincipalChange? {
        var remaining = index
        for step in steps {
            if remaining < step.statements.count { return step.change }
            remaining -= step.statements.count
        }
        return nil
    }
}
