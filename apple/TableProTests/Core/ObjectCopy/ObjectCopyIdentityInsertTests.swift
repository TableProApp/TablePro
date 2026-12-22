//
//  ObjectCopyIdentityInsertTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct ServerRefusal: LocalizedError, Equatable {
    var errorDescription: String? { "Cannot find the object or you do not have permissions." }
}

private final class IdentityCopyDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var sql: [String] = []
    private var refusedOffs: Int
    private let streamed: [[PluginCellValue]]
    private let refusesOnFor: String?
    private let failsWrites: Bool
    private let cancelsOnWrite: Bool

    init(
        streamed: [[PluginCellValue]] = [],
        refusesOnFor: String? = nil,
        refusedOffs: Int = 0,
        failsWrites: Bool = false,
        cancelsOnWrite: Bool = false
    ) {
        self.streamed = streamed
        self.refusesOnFor = refusesOnFor
        self.refusedOffs = refusedOffs
        self.failsWrites = failsWrites
        self.cancelsOnWrite = cancelsOnWrite
    }

    var events: [String] { lock.withLock { log } }
    var inserts: [String] { lock.withLock { sql } }
    var supportsTransactions: Bool { true }

    private func record(_ event: String) { lock.withLock { log.append(event) } }

    func quoteIdentifier(_ name: String) -> String { "[\(name)]" }
    func sessionTransactionState() async -> PluginSessionTransactionState { .idle }
    func beginTransaction() async throws { record("begin") }
    func commitTransaction() async throws { record("commit") }
    func rollbackTransaction() async throws { record("rollback") }
    func disconnect() { record("disconnect") }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let rows = streamed
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["id", "name"], columnTypeNames: [])))
            continuation.yield(.rows(rows))
            continuation.finish()
        }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        guard query.hasPrefix("SET IDENTITY_INSERT") else { return try write(query) }
        record(query)
        if let refusesOnFor, query.hasSuffix(" ON"), query.contains(refusesOnFor) { throw ServerRefusal() }
        let isRefused = lock.withLock { () -> Bool in
            guard query.hasSuffix(" OFF"), refusedOffs > 0 else { return false }
            refusedOffs -= 1
            return true
        }
        if isRefused { throw ServerRefusal() }
        return .empty
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try write(query)
    }

    private func write(_ query: String) throws -> PluginQueryResult {
        lock.withLock {
            log.append("insert")
            sql.append(query)
        }
        if cancelsOnWrite { withUnsafeCurrentTask { $0?.cancel() } }
        if failsWrites { throw ServerRefusal() }
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 2, executionTime: 0)
    }
}

@MainActor
private final class CopyProvider: ScopedMetadataProviding {
    private let drivers: [UUID: DatabaseDriver]

    init(drivers: [UUID: DatabaseDriver]) {
        self.drivers = drivers
    }

    func withMetadataDriver<T: Sendable>(
        scope: DatabaseScope,
        workload: MetadataConnectionPool.Workload,
        _ body: @Sendable @escaping (DatabaseDriver) async throws -> T
    ) async throws -> T {
        guard let driver = drivers[scope.connectionId] else { throw DatabaseError.notConnected }
        return try await body(driver)
    }

    func browseScope(for connectionId: UUID) -> DatabaseScope? { nil }
}

struct ObjectCopyIdentityInsertTests {
    private static let on = "SET IDENTITY_INSERT [orders] ON"
    private static let off = "SET IDENTITY_INSERT [orders] OFF"
    private static let rows: [[PluginCellValue]] = [[.text("7"), .text("a")], [.text("9"), .text("b")]]
    private static let serverSideInsert = SyncStatement(
        sql: "INSERT INTO [orders] ([id], [name]) SELECT [id], [name] FROM [shop].[orders]",
        objectName: "orders",
        summary: "server side"
    )

    private static func session(_ table: String) -> ObjectCopyIdentityInsert {
        .session(ExplicitIdentityInsert.sessionStatements(for: "[\(table)]"))
    }

    private func step(
        _ table: String = "orders",
        identityInsert: ObjectCopyIdentityInsert?,
        serverSideInsert: SyncStatement? = nil,
        copiesIdentityColumn: Bool = false
    ) -> ObjectCopyTableStep {
        ObjectCopyTableStep(
            selection: ObjectCopySelection(kind: .table, name: table, schema: nil),
            dropStatements: [],
            sequenceStatements: [],
            createStatements: [],
            truncateStatements: [],
            columns: ["id", "name"],
            primaryKeyColumns: ["id"],
            sourceQuery: "SELECT [id], [name] FROM [\(table)]",
            targetTable: table,
            targetSchema: nil,
            estimatedRows: nil,
            copiesData: true,
            copiesIdentityColumn: copiesIdentityColumn,
            serverSideInsert: serverSideInsert,
            note: nil,
            identityInsert: identityInsert
        )
    }

    private static func endpoint(_ type: DatabaseType, database: String = "shop") -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(connectionId: UUID(), database: database, schema: nil),
            connectionName: type.rawValue,
            databaseType: type,
            safeModeLevel: .silent,
            color: .blue
        )
    }

    private func copy(
        _ step: ObjectCopyTableStep,
        from source: IdentityCopyDriver,
        to target: IdentityCopyDriver,
        on type: DatabaseType
    ) async throws -> ObjectCopyRowCopier.Outcome {
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: type), pluginDriver: target)
        return try await IdentityInsertSession.withSession(on: adapter) { session in
            try await ObjectCopyRowCopier(step: step, sourceDatabaseType: .mysql, targetDatabaseType: type)
                .copy(from: source, to: target, identityInsert: session) { _ in }
        }
    }

    // MARK: - The copier

    @Test("Every batch runs between one ON and one OFF", arguments: [DatabaseType.mssql, .dameng])
    func batchesRunInsideTheScope(type: DatabaseType) async throws {
        let wide = String(repeating: "a", count: 400_000)
        let source = IdentityCopyDriver(streamed: (0..<6).map { [.text(String($0)), .text(wide)] })
        let target = IdentityCopyDriver()

        let outcome = try await copy(step(identityInsert: Self.session("orders")), from: source, to: target, on: type)

        #expect(outcome.inserted == 6)
        #expect(target.events.first == Self.on)
        #expect(target.events.last == Self.off)
        let batches = target.events.dropFirst().dropLast()
        #expect(batches.count > 1)
        #expect(batches.allSatisfy { $0 == "insert" })
    }

    @Test("The server's own INSERT ... SELECT runs inside the scope", arguments: [DatabaseType.mssql, .dameng])
    func serverSideInsertRunsInsideTheScope(type: DatabaseType) async throws {
        let target = IdentityCopyDriver()

        _ = try await copy(
            step(identityInsert: Self.session("orders"), serverSideInsert: Self.serverSideInsert),
            from: IdentityCopyDriver(), to: target, on: type
        )

        #expect(target.events == [Self.on, "insert", Self.off])
        #expect(target.inserts == [Self.serverSideInsert.sql])
    }

    @Test("A failed write turns the setting off and keeps the server's error", arguments: [true, false])
    func failedWriteTurnsItOff(onServer: Bool) async throws {
        let target = IdentityCopyDriver(failsWrites: true)
        let step = step(
            identityInsert: Self.session("orders"), serverSideInsert: onServer ? Self.serverSideInsert : nil
        )

        await #expect(throws: ServerRefusal.self) {
            _ = try await copy(step, from: IdentityCopyDriver(streamed: Self.rows), to: target, on: .mssql)
        }

        #expect(target.events == [Self.on, "insert", Self.off])
    }

    @Test("A stopped copy turns the setting off")
    func stoppedCopyTurnsItOff() async throws {
        let target = IdentityCopyDriver(cancelsOnWrite: true)
        let step = step(identityInsert: Self.session("orders"))

        let outcome = try await Task {
            try await copy(step, from: IdentityCopyDriver(streamed: Self.rows), to: target, on: .mssql)
        }.value

        #expect(outcome.cancelled)
        #expect(target.events == [Self.on, "insert", Self.off])
    }

    @Test("A table whose target columns are plain is written with no scope")
    func plainTargetOpensNoScope() async throws {
        let target = IdentityCopyDriver()

        _ = try await copy(
            step(identityInsert: nil), from: IdentityCopyDriver(streamed: Self.rows), to: target, on: .mssql
        )

        #expect(target.events == ["insert"])
    }

    @Test("PostgreSQL's form goes into each streamed INSERT and sends no SET", arguments: [
        DatabaseType.postgresql, .pglite, .kingbasees
    ])
    func overridingGoesIntoTheInsert(type: DatabaseType) async throws {
        let target = IdentityCopyDriver()

        _ = try await copy(
            step(identityInsert: .overridingSystemValue),
            from: IdentityCopyDriver(streamed: Self.rows), to: target, on: type
        )

        #expect(target.events == ["insert"])
        #expect(target.inserts.first?.hasPrefix(
            "INSERT INTO [orders] ([id], [name]) OVERRIDING SYSTEM VALUE VALUES ("
        ) == true)
    }

    // MARK: - Through the runner

    @MainActor
    private func run(
        _ steps: [ObjectCopyTableStep],
        target: IdentityCopyDriver,
        errorHandling: ImportErrorHandling = .stopAndRollback
    ) async throws -> (result: ObjectCopyRunResult, target: PluginDriverAdapter) {
        let sourceEndpoint = Self.endpoint(.mysql)
        let targetEndpoint = Self.endpoint(.mssql, database: "staging")
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mssql), pluginDriver: target)
        try await adapter.connect()
        let provider = CopyProvider(drivers: [
            sourceEndpoint.connectionId: PluginDriverAdapter(
                connection: TestFixtures.makeConnection(type: .mysql),
                pluginDriver: IdentityCopyDriver(streamed: Self.rows)
            ),
            targetEndpoint.connectionId: adapter
        ])
        let plan = ObjectCopyPlan(
            request: ObjectCopyRequest(
                source: sourceEndpoint,
                destination: .existing(targetEndpoint),
                objects: steps.map(\.selection),
                content: .data,
                existingPolicy: .appendData,
                errorHandling: errorHandling
            ),
            createsDatabase: false,
            tableSteps: steps,
            definitionSteps: []
        )
        let result = try await ObjectCopyRunner(manager: provider, gate: AlwaysAllowGate())
            .run(plan, progress: ObjectCopyProgress(progress: Progress()))
        return (result, adapter)
    }

    @MainActor @Test("Two tables of one transaction each open and close their own scope")
    func tablesTakeTurns() async throws {
        let target = IdentityCopyDriver()

        let run = try await run(
            [step(identityInsert: Self.session("orders")), step("lines", identityInsert: Self.session("lines"))],
            target: target
        )

        #expect(run.result.rowsCopied == 4)
        #expect(target.events == [
            "begin",
            Self.on, "insert", Self.off,
            "SET IDENTITY_INSERT [lines] ON", "insert", "SET IDENTITY_INSERT [lines] OFF",
            "commit"
        ])
    }

    @MainActor @Test("A rolled back copy turned the setting off first")
    func rollbackTurnsItOff() async throws {
        let target = IdentityCopyDriver(failsWrites: true)

        let run = try await run([step(identityInsert: Self.session("orders"))], target: target)

        #expect(run.result.rowsCopied == 0)
        #expect(target.events == ["begin", Self.on, "insert", Self.off, "rollback"])
    }

    @MainActor @Test("A refused ON fails its table with the server's reason and leaves the next one to copy")
    func refusedOnFailsTheTable() async throws {
        let target = IdentityCopyDriver(refusesOnFor: "[orders]")

        let run = try await run(
            [step(identityInsert: Self.session("orders")), step("lines", identityInsert: Self.session("lines"))],
            target: target,
            errorHandling: .skipAndContinue
        )

        let failure = try #require(run.result.failures.first)
        #expect(failure.outcome.selection.name == "orders")
        #expect(failure.outcome.error?.contains("do not have permissions") == true)
        #expect(run.result.rowsCopied == 2)
        #expect(target.events.filter { $0 == "insert" }.count == 1)
    }

    @MainActor @Test("A setting that stays on keeps the committed rows and closes the connection")
    func stuckSettingClosesTheConnection() async throws {
        let target = IdentityCopyDriver(refusedOffs: .max)

        let run = try await run([step(identityInsert: Self.session("orders"))], target: target)

        #expect(run.result.rowsCopied == 2)
        #expect(target.events == ["begin", Self.on, "insert", Self.off, "commit", Self.off, "disconnect"])
        #expect(run.target.status == .disconnected)
    }

    // MARK: - Which columns need it

    private static func column(
        _ name: String,
        kind: IdentityKind? = nil,
        extra: String? = nil
    ) -> PluginColumnInfo {
        PluginColumnInfo(name: name, dataType: "int", isNullable: false, extra: extra, identityKind: kind)
    }

    // As PostgreSQL, Oracle and SAP HANA read one: the kind beside the options, and no `extra`.
    private static func identityColumn(_ name: String, kind: IdentityKind) -> PluginColumnInfo {
        PluginColumnInfo(
            name: name,
            dataType: "integer",
            isNullable: false,
            isPrimaryKey: true,
            identityKind: kind,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            classificationTypeName: nil,
            columnCheck: nil,
            identity: PluginIdentityOptions(seed: "1", increment: "1", kind: kind)
        )
    }

    private static func draft(
        from source: DatabaseType,
        _ sourceColumns: [PluginColumnInfo],
        to target: DatabaseType,
        existing targetColumns: [PluginColumnInfo]? = nil,
        content: ObjectCopyContent = .structureAndData,
        mapping: [String: String]? = nil,
        targetServerVersion: String? = nil
    ) throws -> ObjectCopyTableDraft {
        let selection = ObjectCopySelection(kind: .table, name: "orders", schema: nil)
        let read = read(sourceColumns)
        let targetRead = targetColumns.map(Self.read)
        return ObjectCopyTableDraft(
            selection: selection,
            read: read,
            snapshot: try #require(read.snapshot),
            targetSnapshot: targetRead?.snapshot,
            targetColumns: targetRead?.columns ?? [],
            existsInTarget: targetRead != nil,
            sourceSchema: nil,
            targetSchema: nil,
            targetServerVersion: targetServerVersion,
            request: ObjectCopyRequest(
                source: endpoint(source),
                destination: .existing(endpoint(target, database: "staging")),
                objects: [selection],
                content: content,
                existingPolicy: .appendData,
                columnMappings: mapping.map { [selection.id: $0] } ?? [:]
            )
        )
    }

    private static func read(_ columns: [PluginColumnInfo]) -> TableStructureRead {
        TableStructureRead(
            table: PluginTableInfo(name: "orders", type: "TABLE", schema: nil, comment: nil),
            columns: columns,
            indexes: [],
            foreignKeys: [],
            metadata: nil,
            failure: nil
        )
    }

    @Test("A MySQL AUTO_INCREMENT key needs the scope in the table the copy creates", arguments: [
        DatabaseType.mssql, .dameng
    ])
    func autoIncrementIntoACreatedTable(target: DatabaseType) throws {
        let draft = try Self.draft(
            from: .mysql, [Self.column("id", extra: "auto_increment"), Self.column("qty")], to: target
        )

        #expect(draft.writesStructure)
        #expect(draft.identityInsert == .identityInsertSession)
        #expect(!draft.copiesIdentityColumn)
    }

    @Test("A created PostgreSQL table takes the values as they are")
    func autoIncrementIntoCreatedPostgres() throws {
        let draft = try Self.draft(from: .mysql, [Self.column("id", extra: "auto_increment")], to: .postgresql)

        #expect(draft.identityInsert == nil)
        #expect(!draft.copiesIdentityColumn)
    }

    @Test("An identity source copied into a plain column needs nothing")
    func identityIntoAPlainColumn() throws {
        let draft = try Self.draft(
            from: .mssql, [Self.column("id", kind: .always, extra: "IDENTITY")],
            to: .mssql, existing: [Self.column("id")]
        )

        #expect(draft.targetColumns == ["id"])
        #expect(draft.identityInsert == nil)
        #expect(!draft.copiesIdentityColumn)
    }

    @Test("A plain column paired by hand with an identity column needs the scope, and leaving it out does not")
    func handPairedColumn() throws {
        let source = [Self.column("legacy_no"), Self.column("qty")]
        let target = [Self.column("id", kind: .always, extra: "IDENTITY"), Self.column("qty")]

        let paired = try Self.draft(
            from: .mysql, source, to: .mssql, existing: target, mapping: ["legacy_no": "id", "qty": "qty"]
        )
        let leftOut = try Self.draft(from: .mysql, source, to: .mssql, existing: target, mapping: ["qty": "qty"])

        #expect(paired.identityInsert == .identityInsertSession)
        #expect(leftOut.identityInsert == nil)
    }

    @Test("An existing GENERATED ALWAYS column is overridden, and a BY DEFAULT one is not")
    func existingPostgresIdentity() throws {
        let source = [Self.column("id")]

        let always = try Self.draft(from: .postgresql, source, to: .postgresql, existing: [Self.column("id", kind: .always)])
        let byDefault = try Self.draft(
            from: .postgresql, source, to: .postgresql, existing: [Self.column("id", kind: .byDefault)]
        )

        #expect(always.identityInsert == .overridingSystemValue)
        #expect(!always.copiesIdentityColumn)
        #expect(byDefault.identityInsert == nil)
        #expect(!byDefault.copiesIdentityColumn)
    }

    @Test("Only an engine with no form for it keeps the warning")
    func engineWithoutAForm() throws {
        let draft = try Self.draft(
            from: .oracle, [Self.column("id")], to: .oracle, existing: [Self.column("id", kind: .always)]
        )

        #expect(draft.identityInsert == nil)
        #expect(draft.copiesIdentityColumn)
    }

    @Test("A created PostgreSQL table keeps an ALWAYS identity and overrides it for the source's keys", arguments: [
        DatabaseType.postgresql, .pglite, .kingbasees
    ])
    func alwaysIdentityIntoCreatedPostgres(type: DatabaseType) throws {
        let draft = try Self.draft(from: type, [Self.identityColumn("id", kind: .always), Self.column("qty")], to: type)

        #expect(draft.identityInsert == .overridingSystemValue)
        #expect(!draft.copiesIdentityColumn)
        #expect(draft.targetStructure.columns.first?.toPlugin().identity?.kind == .always)
        #expect(draft.identityRestartColumns.map(\.name) == ["id"])
    }

    @Test("Before PostgreSQL 10 an ALWAYS identity is created a serial, which takes the keys without OVERRIDING",
          arguments: [DatabaseType.postgresql, .pglite, .kingbasees])
    func alwaysIdentityIntoPostgresWithoutIdentity(type: DatabaseType) throws {
        let old = try Self.draft(
            from: type, [Self.identityColumn("id", kind: .always)], to: type, targetServerVersion: "9.6.24"
        )
        #expect(old.identityInsert == nil)
        let modern = try Self.draft(
            from: type, [Self.identityColumn("id", kind: .always)], to: type, targetServerVersion: "18.7"
        )
        #expect(modern.identityInsert == .overridingSystemValue)
    }

    @Test("A created PostgreSQL BY DEFAULT identity takes the keys as they are")
    func byDefaultIdentityIntoCreatedPostgres() throws {
        let draft = try Self.draft(from: .postgresql, [Self.identityColumn("id", kind: .byDefault)], to: .postgresql)

        #expect(draft.identityInsert == nil)
        #expect(!draft.copiesIdentityColumn)
        #expect(draft.identityRestartColumns.map(\.name) == ["id"])
    }

    @Test("Where no form overrides ALWAYS, the table is created BY DEFAULT and the restart gives ALWAYS back")
    func alwaysIdentityIntoAnEngineWithoutAForm() throws {
        let draft = try Self.draft(from: .oracle, [Self.identityColumn("id", kind: .always)], to: .oracle)

        #expect(draft.targetStructure.columns.first?.toPlugin().identity?.kind == .byDefault)
        #expect(draft.identityInsert == nil)
        #expect(!draft.copiesIdentityColumn)
        #expect(draft.identityRestartColumns.first?.identity?.kind == .always)
    }

    @Test("A structure-only copy keeps ALWAYS and moves no identity")
    func structureOnlyKeepsAlways() throws {
        let draft = try Self.draft(
            from: .oracle, [Self.identityColumn("id", kind: .always)], to: .oracle, content: .structure
        )

        #expect(draft.targetStructure.columns.first?.toPlugin().identity?.kind == .always)
        #expect(draft.identityRestartColumns.isEmpty)
    }

    @Test("An existing table restarts the target's own identity, and only where the copy writes it")
    func existingTableRestartsTheTargetsIdentity() throws {
        let source = [Self.column("legacy_no"), Self.column("qty")]
        let target = [Self.identityColumn("id", kind: .byDefault), Self.column("qty")]

        let paired = try Self.draft(
            from: .mysql, source, to: .postgresql, existing: target, mapping: ["legacy_no": "id", "qty": "qty"]
        )
        let leftOut = try Self.draft(from: .mysql, source, to: .postgresql, existing: target, mapping: ["qty": "qty"])

        #expect(paired.identityRestartColumns.map(\.name) == ["id"])
        #expect(paired.identityRestartColumns.first?.identity?.kind == .byDefault)
        #expect(leftOut.identityRestartColumns.isEmpty)
    }

    @Test("A copy that writes no rows needs nothing")
    func structureOnly() throws {
        let draft = try Self.draft(
            from: .mysql, [Self.column("id", extra: "auto_increment")], to: .mssql, content: .structure
        )

        #expect(draft.identityInsert == nil)
        #expect(!draft.copiesIdentityColumn)
    }

    // MARK: - The plan

    @MainActor @Test("The plan names the table as the target's driver quotes it")
    func planQuotesForTheTarget() async throws {
        let connection = TestFixtures.makeConnection(database: "staging", type: .mssql)
        let scope = DatabaseScope(connectionId: connection.id, database: "staging", schema: nil)
        let adapter = PluginDriverAdapter(connection: connection, pluginDriver: IdentityCopyDriver())
        try await adapter.connect()
        DatabaseManager.shared.injectSession(
            ConnectionSession(connection: connection, driver: adapter), for: connection.id
        )
        MetadataConnectionPool.shared.injectEntry(adapter, scope: scope)
        defer {
            MetadataConnectionPool.shared.closeAll(connectionId: connection.id)
            DatabaseManager.shared.removeSession(for: connection.id)
        }
        let targetEndpoint = DatabaseEndpoint(
            scope: scope, connectionName: "target", databaseType: .mssql, safeModeLevel: .silent, color: .blue
        )
        let draft = try Self.draft(from: .mysql, [Self.column("id", extra: "auto_increment")], to: .mssql)

        let inserts = try await ObjectCopyPlanner(manager: .shared).buildIdentityInserts(
            [draft],
            request: ObjectCopyRequest(
                source: Self.endpoint(.mysql),
                destination: .existing(targetEndpoint),
                objects: [draft.selection],
                content: .structureAndData,
                existingPolicy: .appendData
            ),
            targetEndpoint: targetEndpoint
        )

        #expect(inserts == [draft.selection.id: Self.session("orders")])
    }

    private func plan(_ step: ObjectCopyTableStep) -> ObjectCopyPlan {
        ObjectCopyPlan(
            request: ObjectCopyRequest(
                source: Self.endpoint(.mysql),
                destination: .existing(Self.endpoint(.mssql, database: "staging")),
                objects: [step.selection],
                content: .data,
                existingPolicy: .appendData
            ),
            createsDatabase: false,
            tableSteps: [step],
            definitionSteps: []
        )
    }

    @Test("The preview shows the ON and OFF around the table's rows", arguments: [true, false])
    func previewShowsTheScope(onServer: Bool) throws {
        let insert = onServer ? Self.serverSideInsert : nil
        let script = plan(step(identityInsert: Self.session("orders"), serverSideInsert: insert)).scriptText

        let on = try #require(script.range(of: Self.on))
        let rows = try #require(script.range(of: "SELECT [id], [name] FROM"))
        let off = try #require(script.range(of: Self.off))
        #expect(on.upperBound <= rows.lowerBound)
        #expect(rows.upperBound <= off.lowerBound)
    }

    @Test("The preview of a plain table names no scope")
    func previewWithoutAScope() {
        #expect(!plan(step(identityInsert: nil)).scriptText.contains("IDENTITY_INSERT"))
    }

    @Test("The refusal warning shows only where no form opens the column")
    func warningNeedsARefusingColumn() {
        #expect(plan(step(identityInsert: Self.session("orders"))).warnings.isEmpty)
        #expect(plan(step(identityInsert: nil, copiesIdentityColumn: true)).warnings.count == 1)
    }
}
