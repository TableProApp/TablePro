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

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        try await tables(inSchemas: [effectiveSchema(schema)]).compactMap { Self.tableInfo($0, namesSchema: false) }
    }

    func fetchTables(inSchemas schemas: [String]) async throws -> [PluginTableInfo]? {
        try await tables(inSchemas: schemas).compactMap { Self.tableInfo($0, namesSchema: true) }
    }

    private func tables(inSchemas schemas: [String]) async throws -> [EngineTableSummary] {
        try await call { try await $0.tableSummaries(schemas: schemas, cancel: $1) }
    }

    static func tableInfo(_ table: EngineTableSummary, namesSchema: Bool) -> PluginTableInfo? {
        guard let type = tableType(table.kind) else { return nil }
        return PluginTableInfo(
            name: table.name,
            type: type,
            schema: namesSchema ? table.schema : nil,
            comment: table.comment,
            partitionCount: table.partitions.map { Int(clamping: $0) }
        )
    }

    static func tableType(_ kind: ObjectKindTag) -> String? {
        switch kind {
        case .table: "TABLE"
        case .materializedView: "MATERIALIZED VIEW"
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
        let identity = identityKind(column)
        return PluginColumnInfo(
            name: column.name,
            dataType: column.typeName,
            isNullable: column.nullable,
            isPrimaryKey: column.primaryKey,
            defaultValue: OracleColumnDefault(column)?.text,
            extra: nil,
            charset: nil,
            collation: nil,
            comment: column.comment,
            identityKind: identity,
            isGenerated: column.generated,
            allowedValues: nil,
            generationExpression: column.generatedSql,
            generationKind: column.generated ? .virtual : nil,
            ddlSpelling: OracleColumnClass.ddlSpelling(forDeclaredType: column.typeName),
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            classificationTypeName: OracleColumnClass.typeName(for: column.typeName),
            columnCheck: nil,
            identity: identity.map { PluginIdentityOptions(seed: "", increment: "", kind: $0) }
        )
    }

    private static func identityKind(_ column: StructureColumn) -> IdentityKind? {
        switch column.identity {
        case .always: .always
        case .byDefault: .byDefault
        case nil: column.autoIncrement ? .byDefault : nil
        }
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        let table = tableName(table, schema: schema)
        return try await call { try await $0.indexes(table: table, cancel: $1) }
            .map(Self.indexInfo)
            .sorted { $0.name < $1.name }
    }

    static func indexInfo(_ index: EngineIndex) -> PluginIndexInfo {
        let expressions = index.keys.filter(\.isExpression).map(\.text)
        return PluginIndexInfo(
            name: index.name,
            columns: index.keys.map(\.text),
            isUnique: index.unique,
            isPrimary: index.primary,
            type: "BTREE",
            expressions: expressions.isEmpty ? nil : expressions,
            includedColumns: nil,
            ddlMethodAndKeys: nil,
            ddlWhereClause: nil,
            isValid: nil,
            descendingColumns: index.keys.filter(\.isDescending).map(\.text),
            isConstraint: index.isConstraint,
            schema: index.schema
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
            return try await viewSource(table, schema: schema).sql
        }
        return script.create.map { $0.sql + ";" }.joined(separator: "\n\n")
    }

    // The keys, indexes and comments, for after the rows. The host writes foreign keys itself, last of all.
    func fetchIndexDDL(table: String, schema: String?) async throws -> [String] {
        if let script = try await tableScript(table, schema: schema) { return script.afterRows.map(\.sql) }
        return try await fileScript(of: table, kind: .materializedView, schema: schema)?.afterRows.map(\.sql) ?? []
    }

    func fetchForeignKeyDDL(table: String, schema: String?) async throws -> [String]? {
        try await tableScript(table, schema: schema)?.foreignKeys.map(\.sql)
    }

    func fetchStandaloneTableDDL(table: String, schema: String?) async throws -> PluginStandaloneTableDDL? {
        try await tableScript(table, schema: schema).map(Self.standaloneDDL)
    }

    static func standaloneDDL(_ script: EngineTableScript) -> PluginStandaloneTableDDL {
        PluginStandaloneTableDDL(after: script.foreignKeys.map(\.sql))
    }

    // The object as a file takes it, which its text for the editor is not: SQL*Plus runs some lines of it as commands.
    private func fileScript(
        of name: String,
        kind: ObjectKindTag,
        schema: String?,
        table: String? = nil
    ) async throws -> EngineTableScript? {
        let object = ObjectEntry(schema: effectiveSchema(schema), name: name, kind: kind, parentTable: table)
        do {
            return try await call { try await $0.objectScript(object: object, cancel: $1) }
        } catch let error as OracleEngineError where error.failure == .scriptRunsCommands {
            throw PluginObjectSourceError.notForScript(name)
        }
    }

    // A block ends on a line that is only `/`. The export ends the last statement.
    static func fileText(_ statements: [EngineScriptStatement]) -> String {
        statements.dropLast().map { $0.sql + ($0.isBlock ? "\n/\n" : ";\n") }.joined() + (statements.last?.sql ?? "")
    }

    func definition(
        of name: String,
        kind: ObjectKindTag,
        schema: String?,
        table: String? = nil
    ) async throws -> ObjectSource? {
        let object = ObjectEntry(schema: effectiveSchema(schema), name: name, kind: kind, parentTable: table)
        let source = try await call { try await $0.objectDefinition(object: object, cancel: $1) }
        guard let source, !source.sql.allSatisfy(\.isWhitespace) else { return nil }
        return source
    }

    private func viewSource(_ view: String, schema: String?) async throws -> ObjectSource {
        for kind in [ObjectKindTag.view, .materializedView] {
            if let source = try await definition(of: view, kind: kind, schema: schema) { return source }
        }
        throw Self.noDefinition(of: view)
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        try Self.editorText(try await viewSource(view, schema: schema))
    }

    func fetchViewDefinitionForExport(view: String, schema: String?) async throws -> String {
        for kind in [ObjectKindTag.view, .materializedView] {
            if let script = try await fileScript(of: view, kind: kind, schema: schema) { return Self.fileText(script.create) }
        }
        throw Self.noDefinition(of: view)
    }

    private static func noDefinition(of view: String) -> OracleEngineError {
        OracleEngineError(.queryFailed(
            String(format: String(localized: "Oracle returned no definition for view “%@”."), view)
        ))
    }

    static func editorText(_ source: ObjectSource) throws -> String {
        guard let refusal = source.refusal else { return source.sql }
        throw PluginObjectSourceError.notForEditor(definition: source.sql, reason: editorRefusal(refusal))
    }

    private static func editorRefusal(_ refusal: EditorRefusalTag) -> String {
        switch refusal {
        case .losesTriggers:
            String(localized: "Running this view's definition drops the triggers on the view, so TablePro doesn't open it in the editor.")
        case .splitsApart, .otherSettings, .madeWithOther:
            String(localized: "The editor would run a line of this definition as a statement of its own, so TablePro doesn't open it there.")
        }
    }

    // MARK: - Routines

    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        let schema = effectiveSchema(named(schema))
        return try await call { try await $0.routines(schema: schema, cancel: $1) }.map(Self.routineInfo)
    }

    static func routineInfo(_ routine: EngineRoutineSummary) -> PluginRoutineInfo {
        PluginRoutineInfo(
            name: routine.name,
            kind: routine.isFunction ? .function : .procedure,
            schema: routine.schema,
            language: "PL/SQL",
            identity: routine.isFunction ? "FUNCTION" : "PROCEDURE",
            attributes: [PluginObjectAttribute(label: "Status", value: routine.valid ? "VALID" : "INVALID")]
        )
    }

    // The server lists no source for a unit the account can't read, so nothing back means a missing privilege.
    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String {
        let kind: ObjectKindTag = routine.kind == .procedure ? .procedure : .function
        guard let source = try await definition(of: routine.name, kind: kind, schema: named(routine.schema)) else {
            throw PluginObjectSourceError.insufficientPrivilege(routine.name)
        }
        return source.sql
    }

    func fetchRoutineDDLForExport(_ routine: PluginRoutineInfo) async throws -> String {
        let kind: ObjectKindTag = routine.kind == .procedure ? .procedure : .function
        guard let script = try await fileScript(of: routine.name, kind: kind, schema: named(routine.schema)) else {
            throw PluginObjectSourceError.insufficientPrivilege(routine.name)
        }
        return Self.fileText(script.create)
    }

    func fetchTriggerDDLForExport(_ trigger: PluginTriggerInfo) async throws -> String {
        guard let script = try await fileScript(
            of: trigger.name, kind: .trigger, schema: named(trigger.schema), table: trigger.table
        ) else {
            throw PluginObjectSourceError.insufficientPrivilege(trigger.name)
        }
        return Self.fileText(script.create)
    }

    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String {
        if let definition = trigger.definition, !definition.isEmpty { return definition }
        guard let source = try await definition(
            of: trigger.name, kind: .trigger, schema: named(trigger.schema), table: trigger.table
        ) else {
            throw PluginObjectSourceError.insufficientPrivilege(trigger.name)
        }
        return source.sql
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
}
