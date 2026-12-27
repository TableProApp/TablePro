import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProSQLQuoting

// The Mac's export answers, triggers listed (D14). A schema is what the connection lists as a database, so
// `databaseName` is the owner the export groups an object under; empty is the session's own.
nonisolated struct OracleMobileExportCatalog: MobileExportCatalog {
    let driver: OracleEngineDriver
    let script: ExportCatalogScript
    private let routines = ExportCatalogListCache<PluginRoutineInfo>()
    private let triggers = ExportCatalogListCache<PluginTriggerInfo>()

    init(driver: OracleEngineDriver, script: ExportCatalogScript) {
        self.driver = driver
        self.script = script
    }

    var databaseTypeId: String { script.databaseTypeId }

    private func schema(_ databaseName: String) -> String {
        driver.effectiveSchema(databaseName.nilIfEmpty)
    }

    // MARK: - Listing

    func exportObjects(database: String, schema: String?) async throws -> [PluginExportTable] {
        let container = driver.effectiveSchema(schema?.nilIfEmpty ?? database.nilIfEmpty)
        var items = try await driver.fetchTables(schema: container)
            .map { ExportCatalogItems.item($0.name, container: container, kind: .from(tableType: $0.type)) }
        items += await ExportCatalogItems.listing("routines") {
            ExportCatalogItems.routines(try await cachedRoutines(container), container: container)
        }
        items += await ExportCatalogItems.listing("triggers") {
            ExportCatalogItems.triggers(try await cachedTriggers(container), container: container)
        }
        items += await ExportCatalogItems.listing("principals") {
            ExportCatalogItems.principals(try await driver.fetchPrincipals(), container: container)
        }
        return items
    }

    private func cachedRoutines(_ schema: String) async throws -> [PluginRoutineInfo] {
        try await routines.values(for: schema) { try await driver.fetchRoutines(schema: schema) }
    }

    private func cachedTriggers(_ schema: String) async throws -> [PluginTriggerInfo] {
        try await triggers.values(for: schema) { try await driver.fetchAllTriggers(schema: schema) }
    }

    // MARK: - Text

    func quoteIdentifier(_ identifier: String) -> String {
        SQLQuoting.identifier(identifier)
    }

    func escapeStringLiteral(_ value: String) -> String {
        SQLQuoting.stringLiteralBody(value)
    }

    func scriptText(for ddl: String) -> String {
        script.scriptText(for: ddl)
    }

    var lexicalFeatures: SQLLexicalFeatures {
        script.lexicalFeatures
    }

    var tableDDLIncludesForeignKeys: Bool { driver.tableDDLIncludesForeignKeys }

    // MARK: - Definitions

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        try await driver.fetchTableDDL(table: table, schema: schema(databaseName))
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        try await driver.fetchColumns(table: table, schema: schema(databaseName))
    }

    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
        try await driver.fetchAllColumns(schema: schema(databaseName))
    }

    func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo] {
        try await driver.fetchForeignKeys(table: table, schema: schema(databaseName))
    }

    func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]] {
        try await driver.fetchAllForeignKeys(schema: schema(databaseName))
    }

    func fetchIndexDDL(table: String, databaseName: String) async throws -> [String] {
        try await driver.fetchIndexDDL(table: table, schema: schema(databaseName))
    }

    func fetchForeignKeyDDL(table: String, databaseName: String) async throws -> [String]? {
        try await driver.fetchForeignKeyDDL(table: table, schema: schema(databaseName))
    }

    func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
        let schema = schema(object.databaseName)
        switch object.kind {
        case .table:
            return try await driver.fetchTableDDL(table: object.name, schema: schema)
        case .view, .materializedView:
            return try await driver.fetchViewDefinitionForExport(view: object.name, schema: schema)
        case .routine:
            let routine = try ExportCatalogItems.routine(matching: object, in: try await cachedRoutines(schema))
            return try await driver.fetchRoutineDDLForExport(routine)
        case .trigger:
            let trigger = try ExportCatalogItems.trigger(matching: object, in: try await cachedTriggers(schema))
            return try await driver.fetchTriggerDDLForExport(trigger)
        default:
            throw PluginObjectSourceError.unsupported(object.name)
        }
    }

    func dropStatement(for object: PluginExportTable) -> String? {
        let schema = schema(object.databaseName)
        switch object.kind {
        case .trigger:
            return driver.generateDropTriggerSQL(name: object.name, table: object.parentTable ?? "", schema: schema)
        case .routine:
            guard let kind = PluginRoutineKind(rawValue: object.tableType.lowercased()) else { return nil }
            return driver.generateDropRoutineSQL(
                name: object.name, signature: nil, schema: schema, isFunction: kind == .function
            )
        default:
            return driver.generateDropRelationSQL(name: object.name, kind: object.kind, schema: schema)
        }
    }

    func fetchGrantStatements(principal: String, host: String?) async throws -> [String] {
        try await driver.fetchGrantStatementsForExport(for: PluginPrincipalRef(name: principal, host: host))
    }
}

// One statement per call and one row per INSERT, the ceilings `SQLImportStatements` keys by type id. The column types
// reach `executeParameterized`, where the Mac's binder writes each value for its column.
nonisolated struct OracleMobileWriteDialect: MobileWriteDialect {
    let databaseTypeId: String
    let driver: OracleEngineDriver

    func importStatements(table: String, schema: String?, columns: [ColumnInfo]) async throws -> SQLImportStatements {
        SQLImportStatements(
            databaseTypeId: databaseTypeId,
            qualifiedTableName: ImportTableNames.qualified(table, schema: schema) { SQLQuoting.identifier($0) },
            parameterStyle: .questionMark,
            quoteIdentifier: { SQLQuoting.identifier($0) },
            columnTypeNames: ImportTableNames.columnTypeNames(columns)
        )
    }

    func createTableStatements(definition: PluginCreateTableDefinition, schema: String?) throws -> [String] {
        guard let statements = driver.generateCreateTableStatements(
            definition: definition, schema: schema?.nilIfEmpty
        ) else {
            throw ImportTableNames.noStatement
        }
        return statements
    }
}
