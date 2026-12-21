import Foundation
import TableProDamengCore
import TableProPluginKit

// Whether a statement may run again on a rebuilt connection: only when running it twice equals running it once, since
// the server may have applied the first attempt before the connection died.
enum DamengReplayPolicy {
    // Reads that call nothing beyond DM8's read-only built-ins, and the driver's own session statements.
    case replayable
    // Anything that can change data: the lost attempt may have committed.
    case reportFailure
}

enum DamengTransactionHold {
    case none
    case open
    case lost
}

extension DamengPluginDriver {
    // Rebuilds a connection that died under a statement and runs it once more, as MySQL does. A Stop is never retried.
    func executeWithReconnect(
        query: String,
        parameters: [PluginCellValue],
        rowCap: Int?,
        replay: DamengReplayPolicy,
        hostSplit: Bool = false,
        byteLimit: Int? = nil,
        action: UInt64? = nil,
        isRetry: Bool = false
    ) async throws -> PluginQueryResult {
        try refuseWriteOutsideLostTransaction(replay)
        let held = transactionHold
        let started = connection.statementsStarted
        defer { if connection.statementsStarted != started { noteStatementRan(replay: replay) } }
        do {
            return try await followingSession(query, replay: replay, action: action) {
                try await executeOnce(
                    query: query,
                    parameters: parameters,
                    rowCap: rowCap,
                    hostSplit: hostSplit,
                    byteLimit: byteLimit,
                    action: action
                )
            }
        } catch let error as DamengError where error.closedConnection && held == .open {
            throw transactionLost()
        } catch let error as DamengError where !isRetry && mayReplay(error, policy: replay) {
            try await reconnect()
            return try await executeWithReconnect(
                query: query,
                parameters: parameters,
                rowCap: rowCap,
                replay: replay,
                hostSplit: hostSplit,
                byteLimit: byteLimit,
                action: action,
                isRetry: true
            )
        }
    }

    // Reads back what the statement may have changed in its session. A failure reads it back too: a block that fails
    // after its SET SCHEMA leaves the schema moved (measured).
    func followingSession<T>(
        _ query: String,
        replay: DamengReplayPolicy,
        action: UInt64?,
        _ run: () async throws -> T
    ) async throws -> T {
        let change = replay == .replayable ? [] : DamengSessionChange.possible(
            after: query, backslashEscapes: backslashEscapes, typeNames: DamengPlugin.sqlDialect?.dataTypes ?? []
        )
        do {
            let value = try await run()
            await readSession(change, action: action)
            return value
        } catch {
            await readSession(change, action: action)
            throw error
        }
    }

    private func readSession(_ change: DamengSessionChange, action: UInt64?) async {
        guard !change.isEmpty, connection.isOpen else { return }
        // A stopped action runs nothing more, and its schema still has to be read.
        let action = action.flatMap { connection.isStopped($0) ? nil : $0 }
        // Apart from the caller's task, as a rollback is: the statement's own cancellation would stop these reads too.
        await Task {
            if change.contains(.textEscaping) {
                textEscaping = await detectTextEscaping(action: action)
            }
            if change.contains(.schema) {
                _ = try? await readActiveSchema(action: action)
            }
        }.value
    }

    // The write would land on a session outside the transaction its caller still counts it in.
    func refuseWriteOutsideLostTransaction(_ replay: DamengReplayPolicy) throws {
        guard replay == .reportFailure, transactionHold == .lost else { return }
        throw transactionLost()
    }

    func transactionLost() -> DamengError {
        DamengError(message: String(localized: """
            The Dameng connection was lost, so the open transaction was rolled back. \
            Run its statements again.
            """))
    }

    // One rebuild however many statements found the connection dead: each starting its own would retire the one the
    // previous rebuild adopted.
    func reconnect(restoringSchema schema: String? = nil) async throws {
        let target = schema ?? activeSchema
        let rebuild: (task: Task<Void, any Error>, isOwn: Bool) = sessionLock.withLock {
            if let inFlight = reconnectInFlight { return (inFlight, false) }
            reconnectGeneration &+= 1
            let generation = reconnectGeneration
            let task = Task { [weak self] in
                guard let self else { return }
                // Cleared only while this rebuild owns the slot, or a late cancelled one would wipe its replacement.
                defer {
                    self.sessionLock.withLock {
                        if self.reconnectGeneration == generation { self.reconnectInFlight = nil }
                    }
                }
                try await self.rebuildSession(restoringSchema: target)
            }
            reconnectInFlight = task
            return (task, true)
        }
        try await rebuild.task.value
        // Another caller's rebuild restored the schema it asked for, so a caller switching elsewhere applies its own.
        guard !rebuild.isOwn, let target, !target.isEmpty, target != activeSchema else { return }
        try await applySchema(target)
    }

    // Restores only what this driver established. The schema is `activeSchema`, not `config.database`: the user may
    // have switched since connecting.
    private func rebuildSession(restoringSchema schema: String?) async throws {
        try Task.checkCancellation()
        try await connection.connect(
            host: config.host,
            port: config.port,
            username: config.username,
            password: config.password,
            timeoutMilliseconds: connectTimeout.reconnectMilliseconds,
            messageLanguage: Self.messageLanguage,
            sessionTimeZoneMinutes: Self.sessionTimeZoneMinutes,
            tls: try DamengTLSSettings(config.ssl, serverName: config.tunneledServerName)
        )
        await prepareSession()
        guard let schema, !schema.isEmpty else { return }
        try await applySchema(schema)
    }
}
