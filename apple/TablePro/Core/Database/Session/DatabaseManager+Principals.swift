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
            _ = try await Self.refuseIfSessionCannotTake(session)
            return (session.principals, try await expected.check(on: session.principals, readingGrantsOf: unloaded))
        }
    }

    // First in each turn, before any read: an open transaction shows the review its own uncommitted grants, and a save
    // would join it (PostgreSQL, SQL Server) or commit it (MySQL, Oracle, Dameng). A probe that fails counts as open
    // where the driver can answer. Returns the state read, for the save's transaction to start from.
    private static func refuseIfSessionCannotTake(_ session: PrincipalSession) async throws -> PluginSessionTransactionState {
        if let reason = try await session.principals.principalStatementsRefusal() {
            throw DatabaseError.queryFailed(reason)
        }
        let state = await session.driver.shieldedSessionTransactionState()
        if let notice = state.openTransactionNotice {
            throw DatabaseError.queryFailed(notice)
        }
        // The app's own transaction would release the locks, so the save would run as the session's and never end.
        if state == .holdsSessionLocks {
            throw DatabaseError.queryFailed(
                String(localized: "This connection holds table locks. Run UNLOCK TABLES, then save again.")
            )
        }
        if state == .unknown, session.driver.supportsTransactions, session.principals.reportsSessionTransactionState {
            throw DatabaseError.queryFailed(
                String(
                    localized: """
                        TablePro could not tell whether a transaction is open on this connection, so nothing was read \
                        or changed. Try again.
                        """
                )
            )
        }
        return state
    }

    // Returns the secrets the server made for the new principals, which this is the one chance to read.
    @discardableResult
    func executePrincipalChanges(
        _ review: PrincipalStatementGenerator.Review,
        databaseType: DatabaseType,
        connectionId: UUID,
        gate: any ExecutionGate = ExecutionGateProvider.shared
    ) async throws -> [IssuedPrincipalSecret] {
        guard !review.statements.isEmpty else { return [] }
        // Refused before the confirmation too, so nobody confirms a save that cannot run.
        try await withPrincipalTurn(connectionId: connectionId) { session in
            _ = try await Self.refuseIfSessionCannotTake(session)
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

        return try await withPrincipalTurn(connectionId: connectionId, writes: true) { session in
            // Read again: another tab can open a transaction while the confirmation waits.
            let sessionState = try await Self.refuseIfSessionCannotTake(session)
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
            let issued: [IssuedPrincipalSecret]
            do {
                issued = try await self.runPrincipalSteps(
                    review.steps, masked: review.statements, on: session, sessionState: sessionState, connectionId: connectionId
                )
            } catch let error as PrincipalApplyError {
                // Without a rollback the statements before it stand, `DROP OWNED` among them.
                if error.disposition != .rolledBack {
                    ran(error.ran + (error.failed.map { [$0] } ?? []))
                }
                throw error
            }
            ran(review.statements.map(\.sql))
            return issued
        }
    }

    private func runPrincipalSteps(
        _ steps: [PrincipalStatementGenerator.Step],
        masked: [SchemaStatement],
        on session: PrincipalSession,
        sessionState: PluginSessionTransactionState,
        connectionId: UUID
    ) async throws -> [IssuedPrincipalSecret] {
        let driver = session.driver
        let statements = steps.flatMap(\.statements)
        let shown = masked.map(\.sql)
        let mask = PrincipalPasswordMask(changes: steps.map(\.change), statements: statements, masked: masked)
        // The turn refused an open transaction, so any the app opens is its own. An engine that commits these
        // statements implicitly runs them unwrapped.
        let transaction = try await AppWriteTransaction.begin(
            on: .host(driver),
            commitMode: .automatic,
            wraps: session.principals.rollsBackPrincipalStatements,
            sessionState: sessionState
        )

        var appliedCount = 0
        var issued: [IssuedPrincipalSecret] = []
        do {
            for statement in statements {
                let result = try await driver.execute(query: statement.sql)
                if let principal = Self.change(at: appliedCount, in: steps)?.principal,
                   let secret = session.principals.issuedSecret(
                       of: statement.sql, columns: result.columns, rows: result.rows
                   ) {
                    issued.append(IssuedPrincipalSecret(principal: principal, value: secret))
                }
                appliedCount += 1
            }
        } catch {
            let ending = await transaction.rollback()
            let carriesPassword = statements[safe: appliedCount]?.carriesCredentials == true
            // A statement whose reply the connection lost may have run, so it is reported as such and never sent again.
            let lostReply = CommitOutcomeDiagnosis.isConnectionLoss(error) || driver.hasLostConnection
            throw PrincipalApplyError(
                disposition: PrincipalApplyError.Disposition(ending.outcome),
                reason: mask.reason(of: error, refusing: carriesPassword ? Self.change(at: appliedCount, in: steps)?.principal : nil),
                ran: Array(shown.prefix(appliedCount)),
                failed: shown[safe: appliedCount],
                failedMayHaveRun: lostReply,
                notRun: Array(shown.dropFirst(appliedCount + 1)),
                issuedSecrets: issued
            )
        }
        let ending = await transaction.commit()
        guard ending.outcome == .committed else {
            // Every statement ran, and the COMMIT decides whether they stay.
            throw PrincipalApplyError(
                disposition: PrincipalApplyError.Disposition(ending.outcome),
                reason: ending.failure.map { mask.reason(of: $0, refusing: nil) }
                    ?? String(localized: "The save was stopped before the commit, so nothing was changed."),
                ran: shown,
                failed: nil,
                failedMayHaveRun: false,
                notRun: [],
                issuedSecrets: issued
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
        return issued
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
