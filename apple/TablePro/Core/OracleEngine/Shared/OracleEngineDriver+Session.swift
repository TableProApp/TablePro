import Foundation
import os
import TableProFFI
import TableProPluginKit

// The temporary tables the session has rows in, which are gone with it.
nonisolated struct OracleHeldRows: Sendable {
    // A question costs a round trip, so statements a file sends by the thousand don't each get one.
    static let pause: Duration = .seconds(1)

    private var tables: Set<TableName> = []
    // The startup commands put rows there, and do so again on the next session.
    private var atStartup: Set<TableName> = []
    // The server names the tables and not their rows, so any write since could have added to one of them.
    private var wroteSinceStartup = false
    private var isStarting = true
    private var askedAt: ContinuousClock.Instant?

    var state: PluginSessionHeldState {
        tables.isEmpty || (!wroteSinceStartup && tables.isSubset(of: atStartup)) ? [] : .temporaryTableRows
    }

    mutating func startupCommandsFinished() {
        isStarting = false
        atStartup = tables
    }

    mutating func note(_ effect: OracleStatementEffect) {
        guard !isStarting, effect.contains(.writesRows) else { return }
        wroteSinceStartup = true
    }

    func isWorthAsking(afterPersonsStatement: Bool, at now: ContinuousClock.Instant) -> Bool {
        guard !isStarting, !afterPersonsStatement, let askedAt else { return true }
        return now - askedAt >= Self.pause
    }

    mutating func answer(_ tables: some Sequence<TableName>, at now: ContinuousClock.Instant) {
        self.tables = Set(tables)
        askedAt = now
    }
}

// ALTER SESSION SET CONTAINER moves the session the person's statements run on, and not the one that lists the objects.
nonisolated enum OracleContainers: Sendable, Equatable {
    case same
    case differ(listed: String, editor: String)
    // Something ran that can have moved it.
    case unasked

    init(_ database: EnginePrincipalDatabase) {
        guard let listed = database.listed, let editor = database.changed, listed != editor else {
            self = .same
            return
        }
        self = .differ(listed: listed, editor: editor)
    }
}

nonisolated extension OracleEngineDriver {
    // MARK: - Containers

    func requireOneContainer() async throws {
        guard serverRelease?.hasContainers != false else { return }
        // The startup commands follow each other into another container.
        guard !state.withLockUnchecked({ $0.isStarting }) else { return }
        var containers = state.withLockUnchecked { $0.containers }
        if containers == .unasked {
            containers = OracleContainers(try await callSession { try await $0.principalDatabase(cancel: $1) })
            state.withLockUnchecked { $0.containers = containers }
        }
        guard case .differ(let listed, let editor) = containers else { return }
        throw OracleEngineError(.containersDiffer(listed: listed, editor: editor))
    }

    func note(_ effect: OracleStatementEffect) {
        state.withLockUnchecked { state in
            state.heldRows.note(effect)
            if effect.contains(.movesContainer) { state.containers = .unasked }
        }
    }

    // MARK: - Schema

    // A statement can move it, so the session is asked first. It knows nothing before its first statement.
    var currentSchema: String? {
        let (session, signedIn) = state.withLockUnchecked { ($0.session, $0.schema) }
        return session?.currentSchema() ?? signedIn
    }

    func switchSchema(to schema: String) async throws {
        try await callSession { try await $0.useSchema(schema: schema, cancel: $1) }
    }

    // Oracle has no database apart from its schemas, so tab restore's database switch is a schema switch.
    func switchDatabase(to database: String) async throws {
        try await switchSchema(to: database)
    }

    func effectiveSchema(_ schema: String?) -> String {
        schema ?? currentSchema ?? config.username.uppercased()
    }

    func tableName(_ table: String, schema: String?) -> TableName {
        TableName(schema: effectiveSchema(schema), name: table)
    }

    // MARK: - Held rows

    var sessionHeldState: PluginSessionHeldState { state.withLockUnchecked { $0.heldRows.state } }

    func startupCommandsFinished() {
        state.withLockUnchecked { state in
            state.isStarting = false
            state.heldRows.startupCommandsFinished()
        }
    }

    // iOS has nowhere to say what a lost session held.
    func noteHeldRows(after report: OracleRunReport, isPersonsStatement: Bool) async {
        #if !os(iOS)
        guard report.leftSessionOpen, let engine, !engine.isLost(), !Task.isCancelled else { return }
        let now = ContinuousClock.now
        let asks = state.withLockUnchecked {
            $0.heldRows.isWorthAsking(afterPersonsStatement: isPersonsStatement, at: now)
        }
        // The last answer stands where the server gives none.
        guard asks, let held = try? await OracleEngineCall.run(statementStage, { token in
            try await engine.heldState(cancel: token)
        }) else { return }
        state.withLockUnchecked { $0.heldRows.answer(held.temporaryTables, at: .now) }
        #endif
    }
}
