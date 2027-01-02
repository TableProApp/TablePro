//
//  DatabaseManagerSchemaChangeRoutingTests.swift
//  TableProTests
//
//  Pins the fix for #2015 and #2026: a table structure save runs its DDL on the scope
//  the editing tab owns, and moving the shared driver there is a mechanical detail no
//  UI reads. The save must not drag the sidebar, the toolbar or the saved default
//  database onto the edited tab's database. And it runs on a connection of its own
//  wherever the engine can pool one, so its BEGIN never joins a transaction a query tab
//  left open on the session driver.
//

import Combine
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private class SchemaRoutingBaseDriver {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    func connect() async throws {}
    func disconnect() {}

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] { [] }
    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] { [] }
    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] { [] }
    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] { [] }
    func fetchTableDDL(table: String, schema: String?) async throws -> String { "" }
    func fetchViewDefinition(view: String, schema: String?) async throws -> String { "" }
    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        PluginTableMetadata(tableName: table)
    }

    func fetchDatabases() async throws -> [String] { [] }
    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        PluginDatabaseMetadata(name: database)
    }
}

private actor NoteRecordingGate: ExecutionGate {
    private(set) var notes: [String?] = []

    func authorize(_ request: OperationRequest) async -> OperationDecision {
        notes.append(request.note)
        return .denied(reason: "Only asked.")
    }
}

private final class SchemaRoutingDriver: SchemaRoutingBaseDriver, PluginDatabaseDriver, @unchecked Sendable {
    private(set) var executedQueries: [String] = []
    private(set) var switchedDatabases: [String] = []
    var switchDatabaseError: Error?
    private var schema: String?

    override var supportsSchemas: Bool { true }
    override var currentSchema: String? { schema }

    init(currentSchema: String? = nil) {
        self.schema = currentSchema
        super.init()
    }

    func execute(query: String) async throws -> PluginQueryResult {
        executedQueries.append(query)
        if let failingStatement, query.contains(failingStatement) {
            throw DatabaseError.queryFailed("statement timed out")
        }
        let rows = answers.first { query.contains($0.key) }?.value ?? []
        return PluginQueryResult(
            columns: [], columnTypeNames: [], rows: rows.map { $0.map(PluginCellValue.text) }, rowsAffected: 0, executionTime: 0
        )
    }

    // Rows for a query that contains the key.
    var answers: [String: [[String]]] = [:]
    var failingStatement: String?
    var shortfallAfterWriting: String?
    private(set) var statementsRunBeforeShortfallCheck: [Int] = []
    var review = PluginSchemaChangeReview()
    var refusalBeforeWriting: String?
    private(set) var reviewedOperationCounts: [Int] = []
    private(set) var statementsRunBeforeEachCheck: [Int] = []
    private(set) var reviewsCheckedBeforeWriting: [PluginSchemaChangeReview] = []

    func reviewSchemaChange(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation]
    ) async throws -> PluginSchemaChangeReview {
        reviewedOperationCounts.append(operations.count)
        return review
    }

    func schemaChangeRefusalBeforeWriting(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation],
        review: PluginSchemaChangeReview
    ) async throws -> String? {
        statementsRunBeforeEachCheck.append(executedQueries.count)
        reviewsCheckedBeforeWriting.append(review)
        return refusalBeforeWriting
    }

    private(set) var reviewsCheckedAfterWriting: [PluginSchemaChangeReview] = []
    private(set) var changedTableDefinitions: [String] = []

    func schemaChangeShortfallAfterWriting(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation],
        review: PluginSchemaChangeReview
    ) async throws -> String? {
        statementsRunBeforeShortfallCheck.append(executedQueries.count)
        reviewsCheckedAfterWriting.append(review)
        return shortfallAfterWriting
    }

    func tableDefinitionDidChange(table: String, schema: String?) {
        changedTableDefinitions.append(table)
    }

    func switchDatabase(to database: String) async throws {
        if let switchDatabaseError {
            throw switchDatabaseError
        }
        switchedDatabases.append(database)
    }

    func switchSchema(to schema: String) async throws {
        self.schema = schema
    }

    func executeDocumentWrite(_ write: PluginDocumentWrite) async throws {}

    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        "ALTER TABLE \(qualified(table)) ADD COLUMN `\(column.name)` \(column.dataType)"
    }

    func generateModifyIndexSQL(table: String, oldIndexName: String, newIndex: PluginIndexDefinition) -> String? {
        "ALTER TABLE \(qualified(table)) DROP INDEX \(oldIndexName), ADD INDEX \(newIndex.name)"
    }

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String? {
        let columns = definition.columns.map { "`\($0.name)` \($0.dataType)" }.joined(separator: ", ")
        return "CREATE TABLE \(qualified(definition.tableName)) (\(columns))"
    }

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        "ALTER TABLE \(qualified(name)) COMMENT = '\(comment ?? "")'"
    }

    private func qualified(_ table: String) -> String {
        guard let schema, !schema.isEmpty else { return "`\(table)`" }
        return "`\(schema)`.`\(table)`"
    }
}

extension GlobalStateSuites {
    @Suite("DatabaseManager schema change routing")
    @MainActor
    struct DatabaseManagerSchemaChangeRoutingTests {
        /// An engine that changes database on its live connection but cannot pool a second one,
        /// so a save has nowhere to run but the session driver and has to pin it.
        private static let singleConnectionTypeId = "SchemaRoutingSingleConnection"

        private static var singleConnectionType: DatabaseType {
            registerSingleConnectionTypeIfNeeded()
            return DatabaseType(rawValue: singleConnectionTypeId)
        }

        private static func registerSingleConnectionTypeIfNeeded() {
            guard PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: singleConnectionTypeId) == nil else {
                return
            }
            var capabilities = PluginMetadataSnapshot.CapabilityFlags.defaults
            capabilities.supportsConnectionPooling = false
            let snapshot = PluginMetadataSnapshot(
                displayName: singleConnectionTypeId, iconName: "cylinder", defaultPort: 1_234,
                requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: false, primaryUrlScheme: "schemaroutingsingle", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
                supportsHealthMonitor: false, urlSchemes: ["schemaroutingsingle"], postConnectActions: [],
                brandColorHex: "#000000", queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: true,
                capabilities: capabilities, schema: .defaults, editor: .defaults, connection: .defaults
            )
            PluginMetadataRegistry.shared.register(snapshot: snapshot, forTypeId: singleConnectionTypeId)
        }

        private static func makeAddColumnChange(named name: String = "notes") -> SchemaChange {
            var column = EditableColumnDefinition.placeholder()
            column.name = name
            column.dataType = "TEXT"
            return .addColumn(column)
        }

        /// `savedDatabase` is the connection's persisted default, `browseDatabase` is where the
        /// sidebar currently points. The tab's scope is passed separately at every call site so
        /// all three can be distinguished.
        private static func makeSession(
            type: DatabaseType = .mysql,
            savedDatabase: String = "testdb",
            browseDatabase: String? = nil,
            browseSchema: String? = nil
        ) -> (DatabaseConnection, SchemaRoutingDriver) {
            let connection = TestFixtures.makeConnection(database: savedDatabase, type: type)
            let pluginDriver = SchemaRoutingDriver(currentSchema: browseSchema)
            let adapter = PluginDriverAdapter(connection: connection, pluginDriver: pluginDriver)
            var session = ConnectionSession(connection: connection, driver: adapter)
            session.browseDatabase = browseDatabase ?? savedDatabase
            session.browseSchema = browseSchema
            DatabaseManager.shared.injectSession(session, for: connection.id)
            return (connection, pluginDriver)
        }

        /// Stands in for the connection the pool would open on the scope, which the pool puts on
        /// the scope's database and schema before handing it out.
        private static func seedPooledDriver(
            _ connection: DatabaseConnection,
            scope: DatabaseScope
        ) async throws -> SchemaRoutingDriver {
            let pluginDriver = SchemaRoutingDriver(currentSchema: scope.schema)
            let adapter = PluginDriverAdapter(connection: connection, pluginDriver: pluginDriver)
            try await adapter.connect()
            MetadataConnectionPool.shared.injectEntry(adapter, scope: scope)
            return pluginDriver
        }

        private static func composeAndSave(
            changes: [SchemaChange],
            databaseType: DatabaseType,
            scope: DatabaseScope
        ) async throws {
            let script = try await DatabaseManager.shared.schemaChangeStatements(
                tableName: "orders",
                objectKind: .table,
                changes: changes,
                scope: scope
            )
            try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: databaseType, scope: scope)
        }

        private static func tearDown(_ connections: DatabaseConnection...) {
            for connection in connections {
                MetadataConnectionPool.shared.closeAll(connectionId: connection.id)
                DatabaseManager.shared.removeSession(for: connection.id)
            }
        }

        private static func makeScope(
            _ connection: DatabaseConnection,
            database: String,
            schema: String? = nil
        ) -> DatabaseScope? {
            DatabaseScope(connectionId: connection.id, database: database, schema: schema)
        }

        @Test("A save takes a pooled connection wherever the engine can open one")
        func schemaChangeRouteIsPooledWhereverTheEngineCanPool() throws {
            let (pooling, _) = Self.makeSession(savedDatabase: "orders")
            let (single, _) = Self.makeSession(type: Self.singleConnectionType, savedDatabase: "orders")
            defer { Self.tearDown(pooling, single) }

            let poolingScope = try #require(Self.makeScope(pooling, database: "orders"))
            let singleScope = try #require(Self.makeScope(single, database: "orders"))
            let serverScope = try #require(Self.makeScope(pooling, database: ""))

            #expect(DatabaseManager.shared.schemaChangeRoute(for: poolingScope) == .pooled)
            #expect(DatabaseManager.shared.schemaChangeRoute(for: singleScope) == .sessionDriver)
            #expect(DatabaseManager.shared.schemaChangeRoute(for: serverScope) == .sessionDriver)
        }

        @Test("A review's leading statements show in the script, reach the check before writing as composed, and run first")
        func reviewLeadingStatementsRunFirst() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            pooled.review = PluginSchemaChangeReview(leadingStatements: ["PREPARE orders"])

            let script = try await DatabaseManager.shared.schemaChangeStatements(
                tableName: "orders", objectKind: .table, changes: [Self.makeAddColumnChange()], scope: scope
            )
            #expect(script.statements.first?.sql == "PREPARE orders;")
            #expect(script.statements.first?.isDestructive == false)
            #expect(script.operations.count == 1)
            #expect(script.review == PluginSchemaChangeReview(leadingStatements: ["PREPARE orders"]))
            #expect(pooled.reviewedOperationCounts == [1])

            pooled.review = PluginSchemaChangeReview(leadingStatements: ["PREPARE orders AGAIN"])
            try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: .mysql, scope: scope)
            #expect(pooled.reviewsCheckedBeforeWriting == [PluginSchemaChangeReview(leadingStatements: ["PREPARE orders"])])
            #expect(pooled.executedQueries.count == 2)
            #expect(pooled.executedQueries.first == "PREPARE orders;")
            #expect(pooled.executedQueries.last?.contains("ADD COLUMN") == true)
        }

        @Test("A review refusal stops Review Changes and Save with the driver's reason before anything runs")
        func reviewRefusalStopsTheSave() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            pooled.review = PluginSchemaChangeReview(refusal: "Index email_1 uses email.")

            await #expect(throws: SchemaOperationRefusedError(reason: "Index email_1 uses email.")) {
                _ = try await DatabaseManager.shared.schemaChangeStatements(
                    tableName: "orders", objectKind: .table, changes: [Self.makeAddColumnChange()], scope: scope
                )
            }
            #expect(pooled.executedQueries.isEmpty)
            #expect(pooled.statementsRunBeforeEachCheck.isEmpty)
        }

        /// Review Changes composes the same script as Save, so a check that reads the data belongs only on
        /// the path that goes on to write.
        @Test("The check that reads the data runs on Save alone, on the writing connection, before any statement")
        func checkBeforeWritingRunsOnSaveOnly() async throws {
            let (connection, driver) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)

            let script = try await DatabaseManager.shared.schemaChangeStatements(
                tableName: "orders", objectKind: .table, changes: [Self.makeAddColumnChange()], scope: scope
            )
            #expect(pooled.statementsRunBeforeEachCheck.isEmpty)

            try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: .mysql, scope: scope)
            #expect(pooled.statementsRunBeforeEachCheck == [0])
            #expect(driver.statementsRunBeforeEachCheck.isEmpty)
        }

        @Test("A refusal before writing stops the save before its first statement")
        func refusalBeforeWritingStopsTheSave() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            pooled.refusalBeforeWriting = "Some documents hold both a and b."

            await #expect(throws: SchemaOperationRefusedError(reason: "Some documents hold both a and b.")) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }
            #expect(pooled.executedQueries.isEmpty)
        }

        @Test("Schema changes run on the requested connection, not the last activated one")
        func schemaChangeUsesRequestedConnection() async throws {
            let (connectionA, driverA) = Self.makeSession(savedDatabase: "alpha")
            let (connectionB, driverB) = Self.makeSession(savedDatabase: "beta")
            DatabaseManager.shared.lastActiveSessionId = connectionA.id
            defer {
                Self.tearDown(connectionA, connectionB)
                DatabaseManager.shared.lastActiveSessionId = nil
            }

            let scope = try #require(Self.makeScope(connectionB, database: "beta"))
            let pooledB = try await Self.seedPooledDriver(connectionB, scope: scope)
            try await Self.composeAndSave(
                changes: [Self.makeAddColumnChange()],
                databaseType: .mysql,
                scope: scope
            )

            #expect(pooledB.executedQueries.count == 1)
            #expect(pooledB.executedQueries.first?.contains("ADD COLUMN") == true)
            #expect(driverA.executedQueries.isEmpty)
            #expect(driverB.executedQueries.isEmpty)
        }

        /// The session driver holds whatever transaction a query tab left open. A save that ran
        /// there wrapped its DDL in a BEGIN that joined that transaction and a COMMIT that took the
        /// tab's uncommitted work with it, or a ROLLBACK that threw it away.
        @Test("A save runs on the tab's database on its own connection, leaving the session driver alone")
        func schemaChangeRunsOnItsOwnConnectionWithoutMovingTheBrowseCursor() async throws {
            let (connection, driver) = Self.makeSession(
                savedDatabase: "analytics",
                browseDatabase: "inventory"
            )
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            try await Self.composeAndSave(
                changes: [Self.makeAddColumnChange()],
                databaseType: .mysql,
                scope: scope
            )

            #expect(pooled.executedQueries.count == 1)
            #expect(driver.executedQueries.isEmpty)
            #expect(driver.switchedDatabases.isEmpty)

            let session = DatabaseManager.shared.session(for: connection.id)
            #expect(session?.browseDatabase == "inventory")
            #expect(session?.connection.database == "analytics")
        }

        @Test("An engine with one connection pins the session driver to the target database")
        func singleConnectionEnginePinsItsTargetDatabase() async throws {
            let (connection, driver) = Self.makeSession(type: Self.singleConnectionType, savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            try await Self.composeAndSave(
                changes: [Self.makeAddColumnChange()],
                databaseType: Self.singleConnectionType,
                scope: scope
            )

            #expect(!driver.switchedDatabases.isEmpty)
            #expect(driver.switchedDatabases.allSatisfy { $0 == "orders" })
            #expect(driver.executedQueries.count == 1)
        }

        @Test("A failed database pin aborts the save before any DDL runs")
        func failedDatabasePinAbortsSave() async throws {
            let (connection, driver) = Self.makeSession(
                type: Self.singleConnectionType,
                savedDatabase: "orders",
                browseDatabase: "inventory"
            )
            driver.switchDatabaseError = DatabaseError.queryFailed("unknown database")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            await #expect(throws: DatabaseError.self) {
                try await Self.composeAndSave(
                    changes: [Self.makeAddColumnChange()],
                    databaseType: Self.singleConnectionType,
                    scope: scope
                )
            }

            #expect(driver.executedQueries.isEmpty)
        }

        @Test("Engines that need a reconnect to switch database are never switched mid-save")
        func reconnectRequiredEngineIsNotSwitched() async throws {
            let (connection, driver) = Self.makeSession(
                type: .postgresql,
                savedDatabase: "orders"
            )
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            try await Self.composeAndSave(
                changes: [Self.makeAddColumnChange()],
                databaseType: .postgresql,
                scope: scope
            )

            #expect(driver.switchedDatabases.isEmpty)
            #expect(driver.executedQueries.isEmpty)
            #expect(pooled.executedQueries.count == 1)
        }

        @Test("A schema-grouped engine qualifies the DDL with the edited table's schema")
        func schemaGroupedEngineKeepsTableSchema() async throws {
            let (connection, driver) = Self.makeSession(
                type: .mssql,
                savedDatabase: "orders",
                browseDatabase: "inventory",
                browseSchema: "dbo"
            )
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders", schema: "sales"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            try await Self.composeAndSave(
                changes: [Self.makeAddColumnChange()],
                databaseType: .mssql,
                scope: scope
            )

            #expect(pooled.executedQueries.first?.contains("`sales`.`orders`") == true)
            #expect(driver.currentSchema == "dbo")
            #expect(driver.executedQueries.isEmpty)
        }

        @Test("A save announces a structure change to the edited table in the edited tab's scope, not the browse cursor's")
        func schemaChangeAnnouncesTheEditedTable() async throws {
            let (connection, _) = Self.makeSession(
                savedDatabase: "analytics",
                browseDatabase: "inventory"
            )
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            _ = try await Self.seedPooledDriver(connection, scope: scope)
            let outcome = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }

            #expect(outcome.error == nil)
            #expect(outcome.changes == [Self.structureChange(scope)])
            #expect(outcome.refreshes.isEmpty)
        }

        @Test("A save that only sets the comment announces a comment change, and the session driver keeps its columns")
        func commentOnlySaveAnnouncesAComment() async throws {
            let (connection, driver) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            _ = try await Self.seedPooledDriver(connection, scope: scope)
            let outcome = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(
                    changes: [.modifyTableComment(old: nil, new: "Customer orders")],
                    databaseType: .mysql,
                    scope: scope
                )
            }

            #expect(outcome.error == nil)
            #expect(outcome.changes == [AnnouncedChange(scope: scope, name: "orders", kind: .comment, originTabId: nil)])
            #expect(driver.changedTableDefinitions.isEmpty)
        }

        @Test("A save that sets the comment beside a column change announces a structure change")
        func commentWithColumnSaveAnnouncesStructure() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            let outcome = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(
                    changes: [.modifyTableComment(old: nil, new: "Customer orders"), Self.makeAddColumnChange()],
                    databaseType: .mysql,
                    scope: scope
                )
            }

            #expect(outcome.changes == [Self.structureChange(scope)])
            #expect(pooled.executedQueries.last?.contains("COMMENT = 'Customer orders'") == true)
        }

        /// The session driver is not the one the save ran on, and it keeps what it learned about the
        /// table's columns: a MongoDB driver typed a renamed field's writes and later pages by the old
        /// name until a first page read them again.
        @Test("The session's own driver is told the table changed after a save that wrote, and never after a refusal")
        func sessionDriverForgetsTheTableDefinition() async throws {
            let (connection, driver) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            #expect(driver.changedTableDefinitions == ["orders"])
            #expect(pooled.changedTableDefinitions.isEmpty)

            pooled.failingStatement = "ADD COLUMN"
            _ = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }
            #expect(driver.changedTableDefinitions == ["orders", "orders"])

            pooled.failingStatement = nil
            pooled.refusalBeforeWriting = "Some documents hold both a and b."
            _ = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }
            #expect(driver.changedTableDefinitions == ["orders", "orders"])
        }

        @Test("The check after writing is handed the review the save was composed with")
        func checkAfterWritingGetsTheComposedReview() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            let composed = PluginSchemaChangeReview(leadingStatements: ["PREPARE orders"], basis: "entry 1")
            pooled.review = composed
            let script = try await DatabaseManager.shared.schemaChangeStatements(
                tableName: "orders", objectKind: .table, changes: [Self.makeAddColumnChange()], scope: scope
            )
            pooled.review = PluginSchemaChangeReview(basis: "entry 2")
            try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: .mysql, scope: scope)

            #expect(pooled.reviewsCheckedBeforeWriting == [composed])
            #expect(pooled.reviewsCheckedAfterWriting == [composed])
        }

        @Test("A changed index stays the replica identity, unless the server's has changed since the statements were written")
        func replicaIdentityIsKept() async throws {
            let (connection, _) = Self.makeSession(type: .postgresql, savedDatabase: "orders", browseSchema: "sales")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders", schema: "sales"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            pooled.answers = [
                "'indisreplident'": [["1"]],
                "WITH RECURSIVE": [["ix_ref", "sales", "orders", "own"]],
                "a.attnotnull": [["ref"]]
            ]
            let index = EditableIndexDefinition(
                id: UUID(), name: "ix_ref", columns: ["ref"], type: .btree, isUnique: true, isPrimary: false, comment: nil
            )
            let script = try await DatabaseManager.shared.schemaChangeStatements(
                tableName: "orders", objectKind: .table, changes: [.modifyIndex(old: index, new: index)], scope: scope
            )
            #expect(script.statements.count == 2)
            #expect(script.statements.last?.sql.contains("REPLICA IDENTITY USING INDEX") == true)
            try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: .postgresql, scope: scope)
            #expect(pooled.executedQueries.last { $0.contains("REPLICA IDENTITY") } == script.statements.last?.sql)

            let before = pooled.executedQueries.filter { $0.contains("DROP INDEX") }.count
            pooled.answers["WITH RECURSIVE"] = []
            let error = await #expect(throws: SchemaOperationRefusedError.self) {
                try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: .postgresql, scope: scope)
            }
            #expect(error?.reason.contains("replica identity of orders") == true)
            #expect(pooled.executedQueries.filter { $0.contains("DROP INDEX") }.count == before)
        }

        /// The save's questions went to the driver through a cast to the plugin adapter, so a
        /// `DatabaseDriver` of any other kind was never asked and its save ran unchecked.
        @Test("A DatabaseDriver that is not a plugin adapter is asked before and after writing")
        func databaseDriverAnswersThroughTheProtocol() async throws {
            let connection = TestFixtures.makeConnection(database: "orders", type: Self.singleConnectionType)
            let mock = MockDatabaseDriver(connection: connection)
            var session = ConnectionSession(connection: connection, driver: mock)
            session.browseDatabase = "orders"
            DatabaseManager.shared.injectSession(session, for: connection.id)
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let script = SchemaChangeScript(
                tableName: "orders",
                statements: [SchemaStatement(sql: "ALTER orders", description: "Alter", isDestructive: false)],
                operations: [],
                review: PluginSchemaChangeReview()
            )
            mock.schemaChangeRefusalToReturn = "Refused by the driver."
            await #expect(throws: SchemaOperationRefusedError(reason: "Refused by the driver.")) {
                try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: Self.singleConnectionType, scope: scope)
            }
            #expect(!mock.executedQueries.contains("ALTER orders"))

            mock.schemaChangeRefusalToReturn = nil
            mock.schemaChangeShortfallToReturn = "Not finished."
            let outcome = await Self.recordChanges(on: connection.id) {
                try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: Self.singleConnectionType, scope: scope)
            }
            #expect(outcome.error?.localizedDescription == "Not finished.")
            #expect(mock.executedQueries.contains("ALTER orders"))
            #expect(mock.changedTableDefinitions == ["orders"])
        }

        private static func recordChanges(
            on connectionId: UUID,
            during save: () async throws -> Void
        ) async -> (changes: [AnnouncedChange], refreshes: [DataRefreshRequest], error: Error?) {
            let recorder = BroadcastRecorder()
            let cancellables = recorder.observe(connectionId: connectionId)
            defer { cancellables.forEach { $0.cancel() } }
            do {
                try await save()
                return (recorder.objectChanges.map(\.announced), recorder.refreshRequests, nil)
            } catch {
                return (recorder.objectChanges.map(\.announced), recorder.refreshRequests, error)
            }
        }

        private static func structureChange(_ scope: DatabaseScope) -> AnnouncedChange {
            AnnouncedChange(scope: scope, name: "orders", kind: .structure, originTabId: nil)
        }

        /// MongoDB keeps every document an `updateMany` changed before it stopped, and MySQL commits
        /// each DDL statement as it runs, so the rows on screen can describe a table that moved on.
        @Test("A statement that fails once the save has started writing reloads the rows")
        func failureAfterWritingReloadsRows() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            pooled.review = PluginSchemaChangeReview(leadingStatements: ["PREPARE orders"])
            pooled.failingStatement = "ADD COLUMN"

            let outcome = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }
            let error = try #require(outcome.error)
            #expect(error is DatabaseError)
            #expect(error.localizedDescription.contains("statement timed out"))
            #expect(pooled.executedQueries.count == 2)
            #expect(pooled.statementsRunBeforeShortfallCheck.isEmpty)
            #expect(outcome.changes == [Self.structureChange(scope)])
        }

        @Test("A shortfall found after the last statement fails the save with the driver's reason and reloads the rows")
        func shortfallAfterWritingFailsTheSave() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            let reason = "The save did not finish: one document still holds old."
            pooled.shortfallAfterWriting = reason

            let outcome = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }
            let error = try #require(outcome.error)
            #expect(error is DatabaseError)
            #expect(error.localizedDescription == reason)
            #expect(pooled.statementsRunBeforeShortfallCheck == [1])
            #expect(outcome.changes == [Self.structureChange(scope)])
        }

        @Test("The check after writing runs once every statement has run, and a finished save reloads the rows once")
        func finishedSaveChecksAfterItsLastStatement() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            pooled.review = PluginSchemaChangeReview(leadingStatements: ["PREPARE orders"])

            let outcome = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }
            #expect(outcome.error == nil)
            #expect(pooled.statementsRunBeforeShortfallCheck == [2])
            #expect(outcome.changes.count == 1)
        }

        @Test("A save refused before writing reloads nothing")
        func refusalBeforeWritingReloadsNothing() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            pooled.refusalBeforeWriting = "Some documents hold both a and b."

            let outcome = await Self.recordChanges(on: connection.id) {
                try await Self.composeAndSave(changes: [Self.makeAddColumnChange()], databaseType: .mysql, scope: scope)
            }
            #expect(outcome.error is SchemaOperationRefusedError)
            #expect(pooled.statementsRunBeforeShortfallCheck.isEmpty)
            #expect(outcome.changes.isEmpty)
        }

        @Test("An inserted document announces its collection as a rows change and nothing broader")
        func documentWriteAnnouncesItsCollection() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "probe")
            defer { Self.tearDown(connection) }

            let recorder = BroadcastRecorder()
            let cancellables = recorder.observe(connectionId: connection.id)
            defer { cancellables.forEach { $0.cancel() } }

            let scope = try #require(Self.makeScope(connection, database: "probe"))
            try await DatabaseManager.shared.executeDocumentWrite(
                PluginDocumentWrite(table: "people", schema: nil, operation: .insert(document: "{}")),
                statement: "db.people.insertOne({})",
                databaseType: .mysql,
                scope: scope,
                operationDescription: "Insert Document",
                gate: AlwaysAllowGate()
            )

            #expect(recorder.objectChanges.map(\.announced) == [
                .init(scope: scope, name: "people", kind: .rows, originTabId: nil)
            ])
            #expect(recorder.refreshRequests.isEmpty)
        }

        @Test("Saving a changed index asks with the line about what the new one loses")
        func changedIndexSaveCarriesItsWarning() async throws {
            let (connection, _) = Self.makeSession(savedDatabase: "orders")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            let index = EditableIndexDefinition(
                id: UUID(), name: "ix", columns: ["a"], type: .btree, isUnique: false, isPrimary: false, comment: nil
            )
            let script = try await DatabaseManager.shared.schemaChangeStatements(
                tableName: "orders", objectKind: .table, changes: [.modifyIndex(old: index, new: index)], scope: scope
            )
            let gate = NoteRecordingGate()
            await #expect(throws: ExecutionGateError.self) {
                try await DatabaseManager.shared.executeSchemaChanges(script, databaseType: .mysql, scope: scope, gate: gate)
            }
            #expect(script.warning != nil)
            #expect(await gate.notes == [script.warning])
            #expect(pooled.executedQueries.isEmpty)
        }

        private static func invoicesDefinition() -> PluginCreateTableDefinition {
            PluginCreateTableDefinition(
                tableName: "invoices",
                columns: [PluginColumnDefinition(name: "id", dataType: "INT")],
                primaryKeyColumns: []
            )
        }

        @Test(
            "The composer hands over a driver on the tab's schema while the session driver sits on another",
            arguments: [true, false]
        )
        func composerDriverSitsOnTheScopeSchema(pooled: Bool) async throws {
            let type = pooled ? DatabaseType.mssql : Self.singleConnectionType
            let (connection, driver) = Self.makeSession(type: type, savedDatabase: "orders", browseSchema: "dbo")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders", schema: "sales"))
            if pooled {
                _ = try await Self.seedPooledDriver(connection, scope: scope)
            }
            let composedOn = try await DatabaseManager.shared.withSchemaComposer(
                scope: scope,
                route: DatabaseManager.shared.schemaChangeRoute(for: scope)
            ) { _, pluginDriver in
                pluginDriver.currentSchema
            }

            #expect(composedOn == "sales")
            #expect(driver.currentSchema == (pooled ? "dbo" : "sales"))
        }

        @Test("A Create Table draft is composed on the tab's schema and runs unchanged on its own connection")
        func createTableDraftComposesOnTheScopeSchema() async throws {
            let (connection, driver) = Self.makeSession(type: .mssql, savedDatabase: "orders", browseSchema: "dbo")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders", schema: "sales"))
            let pooled = try await Self.seedPooledDriver(connection, scope: scope)
            var column = EditableColumnDefinition.placeholder()
            column.name = "id"
            column.dataType = "INT"
            let plan = CreateTableDraftBuilder.plan(
                tableName: "invoices",
                options: CreateTableOptions(),
                columns: [column],
                indexes: [],
                foreignKeys: [],
                dialect: ForeignKeyDialect.forType(.mssql),
                includesEngineOptions: false
            )

            let composed = try await DatabaseManager.shared.createTableStatements(plan: plan, scope: scope)
            try await DatabaseManager.shared.executeCreateTable(
                statements: composed.statements,
                databaseType: .mssql,
                scope: scope
            )

            #expect(composed.statements == ["CREATE TABLE `sales`.`invoices` (`id` INT)"])
            #expect(pooled.executedQueries == composed.statements)
            #expect(driver.executedQueries.isEmpty)
        }

        @Test("An import's CREATE TABLE is composed on the route that runs it, pinned to the import's schema")
        func importCreateTableComposesOnTheExecutionRoute() async throws {
            let (connection, driver) = Self.makeSession(type: .postgresql, savedDatabase: "orders", browseSchema: "public")
            defer { Self.tearDown(connection) }

            let scope = try #require(Self.makeScope(connection, database: "orders", schema: "sales"))
            let route = DatabaseManager.shared.executionRoute(for: scope)
            let statements = try await DatabaseManager.shared.createTableStatements(
                definition: Self.invoicesDefinition(),
                scope: scope,
                route: route
            )

            #expect(route == .sessionDriver)
            #expect(statements == ["CREATE TABLE `sales`.`invoices` (`id` INT)"])
            #expect(driver.currentSchema == "sales")
        }
    }
}

/// A change without the moment it was made, which no two sends share.
private struct AnnouncedChange: Equatable {
    let scope: DatabaseScope
    let name: String
    let kind: DatabaseObjectChange.Kind
    let originTabId: UUID?
}

private extension DatabaseObjectChange {
    var announced: AnnouncedChange {
        AnnouncedChange(scope: scope, name: name, kind: kind, originTabId: originTabId)
    }
}

/// Filtered by connection, because the subjects are process-wide and other suites send on them
/// while these run.
@MainActor
private final class BroadcastRecorder {
    private(set) var objectChanges: [DatabaseObjectChange] = []
    private(set) var refreshRequests: [DataRefreshRequest] = []

    func observe(connectionId: UUID) -> [AnyCancellable] {
        [
            AppCommands.shared.objectChanged
                .filter { $0.connectionId == connectionId }
                .sink { [weak self] in self?.objectChanges.append($0) },
            AppCommands.shared.refreshData
                .filter { $0.connectionId == connectionId }
                .sink { [weak self] in self?.refreshRequests.append($0) }
        ]
    }
}
