import Foundation
import TableProFFI
import TableProPluginKit

nonisolated extension OracleEngineDriver {
    // MARK: - Schemas

    func fetchSchemas() async throws -> [String] {
        try await call { try await $0.schemas(cancel: $1) }.map(\.name)
    }

    // Oracle has no database apart from its schemas.
    func fetchDatabases() async throws -> [String] {
        try await fetchSchemas()
    }

    // MARK: - Tables

    func objects(in scope: ObjectScopeArg) async throws -> [ObjectEntry] {
        try await call { try await $0.objects(scope: scope, cancel: $1) }
    }

    func objects(schema: String?) async throws -> [ObjectEntry] {
        try await objects(in: .schema(name: effectiveSchema(schema)))
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        try await objects(schema: schema).compactMap { Self.tableInfo($0, namesSchema: false) }
    }

    func fetchTables(inSchemas schemas: [String]) async throws -> [PluginTableInfo]? {
        let wanted = Set(schemas)
        return try await objects(in: .allSchemas)
            .filter { $0.schema.map(wanted.contains) ?? false }
            .compactMap { Self.tableInfo($0, namesSchema: true) }
    }

    static func tableInfo(_ object: ObjectEntry, namesSchema: Bool) -> PluginTableInfo? {
        guard let type = tableType(object.kind) else { return nil }
        return PluginTableInfo(name: object.name, type: type, schema: namesSchema ? object.schema : nil, comment: nil)
    }

    // A materialized view stays listed as the table that holds its rows, as it always was here.
    static func tableType(_ kind: ObjectKindTag) -> String? {
        switch kind {
        case .table, .materializedView: "TABLE"
        case .partitionedTable: "PARTITIONED TABLE"
        case .view: "VIEW"
        case .foreignTable, .sequence, .function, .procedure, .trigger, .dictionary, .key, .other: nil
        }
    }

    // MARK: - Columns, indexes, keys

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        let table = tableName(table, schema: schema)
        return try await call { try await $0.columns(table: table, cancel: $1) }.map(Self.columnInfo)
    }

    static func columnInfo(_ column: StructureColumn) -> PluginColumnInfo {
        PluginColumnInfo(
            name: column.name,
            dataType: column.typeName,
            isNullable: column.nullable,
            isPrimaryKey: column.primaryKey,
            defaultValue: column.generated ? nil : column.defaultValue,
            extra: nil,
            charset: nil,
            collation: nil,
            comment: column.comment,
            identityKind: column.autoIncrement ? .byDefault : nil,
            isGenerated: column.generated,
            allowedValues: nil,
            generationExpression: nil,
            generationKind: column.generated ? .virtual : nil,
            ddlSpelling: OracleColumnClass.ddlSpelling(forDeclaredType: column.typeName),
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            classificationTypeName: OracleColumnClass.typeName(for: column.typeName)
        )
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        let table = tableName(table, schema: schema)
        return try await call { try await $0.indexes(table: table, cancel: $1) }
            .map(Self.indexInfo)
            .sorted { $0.name < $1.name }
    }

    static func indexInfo(_ index: StructureIndex) -> PluginIndexInfo {
        PluginIndexInfo(
            name: index.name,
            columns: index.keys.map { $0.hasSuffix(" DESC") ? String($0.dropLast(5)) : $0 },
            isUnique: index.unique,
            isPrimary: index.primary,
            type: "BTREE"
        )
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        let table = tableName(table, schema: schema)
        return try await call { try await $0.foreignKeys(table: table, cancel: $1) }.flatMap(Self.foreignKeyInfo)
    }

    static func foreignKeyInfo(_ key: StructureForeignKey) -> [PluginForeignKeyInfo] {
        zip(key.columns, key.refColumns).map { column, referenced in
            PluginForeignKeyInfo(
                name: key.name,
                column: column,
                referencedTable: key.refTable,
                referencedColumn: referenced,
                referencedSchema: key.refSchema,
                onDelete: key.onDelete ?? "NO ACTION",
                onUpdate: key.onUpdate ?? "NO ACTION"
            )
        }
    }

    // MARK: - Definitions

    func tableScript(_ table: String, schema: String?) async throws -> EngineTableScript? {
        let table = tableName(table, schema: schema)
        return try await call { try await $0.tableScript(table: table, cancel: $1) }
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        guard let script = try await tableScript(table, schema: schema) else {
            return try await fetchViewDefinition(view: table, schema: schema)
        }
        return script.create.map { $0.sql + ";" }.joined(separator: "\n\n")
    }

    // The keys, indexes and comments, for after the rows. The host writes foreign keys itself, last of all.
    func fetchIndexDDL(table: String, schema: String?) async throws -> [String] {
        try await tableScript(table, schema: schema)?.afterRows.map(\.sql) ?? []
    }

    func definition(of name: String, kind: ObjectKindTag, schema: String?, table: String? = nil) async throws -> String? {
        let object = ObjectEntry(schema: effectiveSchema(schema), name: name, kind: kind, parentTable: table)
        let source = try await call { try await $0.objectDefinition(object: object, cancel: $1) }
        guard let sql = source?.sql, !sql.allSatisfy(\.isWhitespace) else { return nil }
        return sql
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        guard let sql = try await definition(of: view, kind: .view, schema: schema) else {
            throw OracleEngineError(.queryFailed(
                String(format: String(localized: "Oracle returned no definition for view “%@”."), view)
            ))
        }
        return sql
    }

    // MARK: - Routines and triggers

    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        try await objects(schema: routineSchema(schema)).compactMap(Self.routineInfo)
    }

    static func routineInfo(_ object: ObjectEntry) -> PluginRoutineInfo? {
        let kind: PluginRoutineKind
        switch object.kind {
        case .function: kind = .function
        case .procedure: kind = .procedure
        default: return nil
        }
        return PluginRoutineInfo(
            name: object.name,
            kind: kind,
            schema: object.schema,
            language: "PL/SQL",
            identity: kind == .procedure ? "PROCEDURE" : "FUNCTION"
        )
    }

    // The server lists no source for a unit the account can't read, so nothing back means a missing privilege.
    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String {
        let kind: ObjectKindTag = routine.kind == .procedure ? .procedure : .function
        guard let sql = try await definition(of: routine.name, kind: kind, schema: routineSchema(routine.schema)) else {
            throw PluginObjectSourceError.insufficientPrivilege(routine.name)
        }
        return sql
    }

    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String {
        if let definition = trigger.definition, !definition.isEmpty { return definition }
        guard let sql = try await definition(
            of: trigger.name, kind: .trigger, schema: routineSchema(trigger.schema), table: trigger.table
        ) else {
            throw PluginObjectSourceError.insufficientPrivilege(trigger.name)
        }
        return sql
    }

    private func routineSchema(_ schema: String?) -> String? {
        schema?.isEmpty == false ? schema : nil
    }

    // MARK: - Counts and sizes

    // NULL on a table that never had its statistics gathered.
    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        let table = tableName(table, schema: schema)
        return Self.count(try await call { try await $0.rowEstimate(table: table, cancel: $1) })
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        let name = tableName(table, schema: schema)
        let info = try await call { try await $0.tableInfo(table: name, cancel: $1) }
        return Self.tableMetadata(info, table: table)
    }

    static func tableMetadata(_ info: TableInfoRecord, table: String) -> PluginTableMetadata {
        PluginTableMetadata(
            tableName: table,
            dataSize: info.dataBytes.map { Int64(clamping: $0) },
            indexSize: info.indexBytes.map { Int64(clamping: $0) },
            totalSize: info.totalBytes.map { Int64(clamping: $0) },
            rowCount: count(info.rows).map(Int64.init),
            comment: info.comment
        )
    }

    static func count(_ rows: RowEstimate) -> Int? {
        switch rows {
        case .exact(let rows), .approximate(let rows): Int(clamping: rows)
        case .unknown: nil
        }
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        let tables = try await objects(schema: database).filter { Self.tableType($0.kind) == "TABLE" }
        return PluginDatabaseMetadata(name: database, tableCount: tables.count)
    }
}
