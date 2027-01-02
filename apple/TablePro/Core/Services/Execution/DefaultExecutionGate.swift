//
//  DefaultExecutionGate.swift
//  TablePro
//

import Foundation
import TableProSQLGrammar

internal actor DefaultExecutionGate: ExecutionGate {
    private let confirming: OperationConfirming
    private let authenticating: OperationAuthenticating
    private let safeModeLevelResolver: @Sendable (UUID) async -> SafeModeLevel
    private let forcesWriteResolver: @Sendable (DatabaseType) async -> Bool
    private let connectionNameResolver: @Sendable (UUID) async -> String?
    private let readOnlyFunctionPolicyResolver: @Sendable (UUID, DatabaseType) async -> ReadOnlyFunctionPolicy
    private let bareNameCallResolver: @Sendable (OperationRequest, SQLBareNameReading) async -> Bool
    private let auditLog: any ExecutionAuditLogging

    // `LAContext` shows "<app> is trying to <reason>." and adds the closing mark in every language, so each
    // translation is a lowercase phrase with no period.
    static var authenticationReason: String {
        String(localized: "execute database operations")
    }

    init(
        confirming: OperationConfirming,
        authenticating: OperationAuthenticating,
        safeModeLevelResolver: @escaping @Sendable (UUID) async -> SafeModeLevel,
        forcesWriteResolver: @escaping @Sendable (DatabaseType) async -> Bool,
        connectionNameResolver: @escaping @Sendable (UUID) async -> String? = { _ in nil },
        readOnlyFunctionPolicyResolver: @escaping @Sendable (UUID, DatabaseType) async -> ReadOnlyFunctionPolicy = { _, _ in
            ReadOnlyFunctionPolicy()
        },
        bareNameCallResolver: @escaping @Sendable (OperationRequest, SQLBareNameReading) async -> Bool = { _, reading in
            reading.callsOutright
        },
        auditLog: any ExecutionAuditLogging = ExecutionAuditLog.shared
    ) {
        self.confirming = confirming
        self.authenticating = authenticating
        self.safeModeLevelResolver = safeModeLevelResolver
        self.forcesWriteResolver = forcesWriteResolver
        self.connectionNameResolver = connectionNameResolver
        self.readOnlyFunctionPolicyResolver = readOnlyFunctionPolicyResolver
        self.bareNameCallResolver = bareNameCallResolver
        self.auditLog = auditLog
    }

    // Records every outcome once, whichever return `decide` leaves by.
    func authorize(_ request: OperationRequest) async -> OperationDecision {
        let decision = await decide(request)
        await auditLog.record(request: request, decision: decision)
        return decision
    }

    static var readOnlyWriteRefusal: String {
        String(localized: "Cannot execute write queries: TablePro's Safe Mode is set to read-only for this connection")
    }

    private func decide(_ request: OperationRequest) async -> OperationDecision {
        let level = await safeModeLevelResolver(request.connectionId)
        let caps = request.capabilities

        let databaseType = request.databaseType
        let readings = SQLLexicalResolver.readings(for: databaseType, connectionId: request.connectionId)
        let tier = request.sql.map { QueryClassifier.classifyTier($0, databaseType: databaseType, readings: readings) }
        let isDestructive = request.kind.declaresDestructive
            || request.sql.map { QueryClassifier.isDangerousQuery($0, databaseType: databaseType, readings: readings) } == true
        let isMultiStatement = request.sql.map {
            QueryClassifier.isMultiStatement($0, databaseType: databaseType, readings: readings)
        } ?? false
        let effectiveWrite = await resolveEffectiveWrite(request, tier: tier)

        if let denial = capabilityDenial(
            effectiveWrite: effectiveWrite,
            isDestructive: isDestructive,
            isMultiStatement: isMultiStatement,
            caps: caps
        ) {
            return .denied(reason: denial)
        }

        if level.blocksAllWrites, effectiveWrite {
            return .denied(reason: Self.readOnlyWriteRefusal, cause: .readOnly)
        }

        if level.blocksAllWrites, request.kind != .metadataRead, let sql = request.sql,
           let refusal = await readOnlyFunctionRefusal(request, sql: sql) {
            return refusal
        }

        // Narrower than `effectiveWrite`, which a driver that cannot open read-only sets for every `GET` sent to Redis.
        let isWriteStatement = request.kind.declaresWrite || tier == .write || tier == .destructive

        let isMetadataRead = request.kind == .metadataRead
        let needsConfirmation = !isMetadataRead
            && (isDestructive
                || (isWriteStatement && caps.contains(.confirmsWrites))
                || (level.requiresConfirmation && (effectiveWrite || level.appliesToAllQueries)))
        var hasPrompted = false
        if needsConfirmation, !caps.contains(.preCleared), !caps.contains(.confirmationPreCleared) {
            if caps.contains(.cannotPrompt) {
                return .denied(reason: String(localized: "Confirmation is required for this operation"))
            }
            let confirmed = await confirming.confirm(
                OperationConfirmationRequest(
                    sql: request.sql,
                    operationDescription: request.operationDescription,
                    connectionId: request.connectionId,
                    connectionName: await connectionNameResolver(request.connectionId),
                    databaseType: request.databaseType,
                    caller: request.caller,
                    isDestructive: isDestructive,
                    scope: request.scope,
                    statements: request.statements,
                    note: request.note
                )
            )
            guard confirmed else {
                return .denied(reason: String(localized: "Operation cancelled by user"), cause: .cancelledByUser)
            }
            hasPrompted = true
        }

        let needsAuthentication = !isMetadataRead
            && level.requiresAuthentication && (effectiveWrite || level.appliesToAllQueries)
        if needsAuthentication, !caps.contains(.preCleared) {
            if caps.contains(.cannotPrompt) {
                return .denied(reason: String(localized: "Authentication is required for this operation"))
            }
            let authenticated = await authenticating.authenticate(reason: Self.authenticationReason)
            guard authenticated else {
                return .denied(reason: String(localized: "Authentication required to execute write operations"))
            }
            hasPrompted = true
        }

        // The level can be raised in another window, or by a configuration profile, while the prompt waits.
        if hasPrompted, effectiveWrite, await safeModeLevelResolver(request.connectionId).blocksAllWrites {
            return .denied(reason: Self.readOnlyWriteRefusal, cause: .readOnly)
        }

        return .authorized(
            OperationReceipt(
                connectionId: request.connectionId,
                kind: request.kind,
                effectiveWrite: effectiveWrite,
                grantedAt: Date(),
                token: UUID()
            )
        )
    }

    // The classifier tiers `SELECT purge_orders()` as a read. Where the driver cannot run it in the engine's read-only
    // mode and a function on the engine can write, a call off the built-in list is one the gate cannot tell from a
    // write, so Read-Only refuses it like one, whatever the caller was cleared for. Oracle and Dameng also call a
    // function named bare, as in `SELECT purge_orders FROM dual`, which the session's catalog tells from a column.
    // Nil runs it.
    private func readOnlyFunctionRefusal(_ request: OperationRequest, sql: String) async -> OperationDecision? {
        let policy = await readOnlyFunctionPolicyResolver(request.connectionId, request.databaseType)
        guard policy.functionsCanWrite else { return nil }
        let databaseType = request.databaseType
        let readings = SQLLexicalResolver.readings(for: databaseType, connectionId: request.connectionId)
        var callsFunction = ReadOnlyFunctionCalls.callsUnlistedFunction(sql, databaseType: databaseType, readings: readings)
        if !callsFunction,
           let reading = ReadOnlyFunctionCalls.bareNameReading(sql, databaseType: databaseType, readings: readings),
           !reading.namesNothing {
            callsFunction = await bareNameCallResolver(request, reading)
        }
        guard callsFunction else { return nil }
        guard let level = policy.levelThatRunsIt else {
            return .denied(
                reason: String(
                    localized: "Cannot run this query: it calls a function that can change data, and Safe Mode is held at Read-Only for this connection."
                ),
                cause: .readOnly
            )
        }
        return .denied(
            reason: String(
                format: String(
                    localized: "Cannot run this query at Read-Only: it calls a function that can change data. Switch Safe Mode to %@ to run it."
                ),
                level.displayName
            ),
            cause: .readOnly
        )
    }

    private func resolveEffectiveWrite(_ request: OperationRequest, tier: QueryTier?) async -> Bool {
        if request.kind == .metadataRead {
            return false
        }
        if request.kind.declaresWrite {
            return true
        }
        if tier == .write || tier == .destructive {
            return true
        }
        return await forcesWriteResolver(request.databaseType)
    }

    private func capabilityDenial(
        effectiveWrite: Bool,
        isDestructive: Bool,
        isMultiStatement: Bool,
        caps: CallerCapabilities
    ) -> String? {
        if isDestructive, !caps.contains(.mayRunDestructive) {
            return String(localized: "Destructive operations are not permitted for this client")
        }
        if effectiveWrite, !caps.contains(.mayWrite) {
            return String(localized: "Write operations are not permitted for this client")
        }
        if isMultiStatement, !caps.contains(.mayRunMultiStatement) {
            return String(localized: "Multiple statements are not permitted for this client")
        }
        return nil
    }
}
