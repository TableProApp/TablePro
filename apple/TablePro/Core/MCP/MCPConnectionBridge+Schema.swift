import Foundation
import os
import TableProMCP
import TableProPluginKit

extension MCPConnectionBridge {
    static let rowCountFanOutLimit = 200

    func listTables(scope: DatabaseScope, includeRowCounts: Bool) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)

        let tables = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await driver.fetchTables(schema: scope.schema)
        }
        let ordered = Self.sortedTables(tables)

        guard includeRowCounts, ordered.count <= Self.rowCountFanOutLimit else {
            return .object([
                "tables": .array(ordered.map { Self.encode(table: $0, rowCount: $0.rowCount) }),
                "database": .string(scope.database),
                "schema": scope.schema.map(JsonValue.string) ?? JsonValue.null,
                "row_counts_included": .bool(false)
            ])
        }

        let names = ordered.map(\.name)
        let counts = try await DatabaseManager.shared.withMetadataDriver(
            scope: scope,
            workload: .bulk
        ) { driver in
            var resolved: [String: Int] = [:]
            for name in names {
                if let count = try? await driver.fetchApproximateRowCount(table: name, schema: scope.schema) {
                    resolved[name] = count
                }
            }
            return resolved
        }

        return .object([
            "tables": .array(ordered.map { Self.encode(table: $0, rowCount: counts[$0.name] ?? $0.rowCount) }),
            "database": .string(scope.database),
            "schema": scope.schema.map(JsonValue.string) ?? JsonValue.null,
            "row_counts_included": .bool(true),
            "row_counts_are_approximate": .bool(true)
        ])
    }

    func describeTable(scope: DatabaseScope, table: String) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schema = scope.schema

        return try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            let columns = try await driver.fetchColumns(table: table, schema: schema)
            let indexes = try await driver.fetchIndexes(table: table, schema: schema)
            let foreignKeys = try await driver.fetchForeignKeys(table: table, schema: schema)
            let checkConstraints = (try? await driver.fetchCheckConstraints(table: table, schema: schema)) ?? []
            let approximateRowCount = (
                try? await driver.fetchApproximateRowCount(table: table, schema: schema)
            ) ?? nil
            let ddl = await MCPConnectionBridge.composedTableDDL(
                driver: driver, table: table, schema: schema
            )

            return MCPConnectionBridge.encode(description: TableDescription(
                table: table,
                database: scope.database,
                schema: schema,
                columns: columns,
                indexes: indexes,
                foreignKeys: foreignKeys,
                checkConstraints: checkConstraints,
                ddl: ddl,
                approximateRowCount: approximateRowCount
            ))
        }
    }

    struct TableDescription {
        let table: String
        let database: String
        let schema: String?
        let columns: [ColumnInfo]
        let indexes: [IndexInfo]
        let foreignKeys: [ForeignKeyInfo]
        let checkConstraints: [CheckConstraintInfo]
        let ddl: String?
        let approximateRowCount: Int?
    }

    static func encode(description: TableDescription) -> JsonValue {
        var result: [String: JsonValue] = [
            "table": .string(description.table),
            "database": .string(description.database),
            "schema": description.schema.map { .string($0) } ?? .null,
            "columns": .array(description.columns.map(encode(column:))),
            "indexes": .array(description.indexes.map(encode(index:))),
            "foreign_keys": .array(description.foreignKeys.map(encode(foreignKey:))),
            "check_constraints": .array(description.checkConstraints.map(encode(checkConstraint:)))
        ]
        if let ddl = description.ddl {
            result["ddl"] = .string(ddl)
        }
        if let approximateRowCount = description.approximateRowCount {
            result["approximate_row_count"] = .int(approximateRowCount)
        }
        return .object(result)
    }

    func listDatabases(connectionId: UUID) async throws -> JsonValue {
        let (driver, _) = try await resolveDriver(connectionId)
        let databases = try await DatabaseManager.shared.trackOperation(sessionId: connectionId) {
            try await driver.fetchDatabases()
        }
        return .object(["databases": .array(databases.sorted().map { .string($0) })])
    }

    func listSchemas(scope: DatabaseScope) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schemas = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await driver.fetchSchemas()
        }
        return .object([
            "schemas": .array(schemas.sorted().map { .string($0) }),
            "database": .string(scope.database)
        ])
    }

    /// The table's own statement plus the indexes it does not declare, because a caller asking for
    /// a table's DDL wants what recreates it, not the half the export replays first.
    static func composedTableDDL(driver: DatabaseDriver, table: String, schema: String?) async -> String? {
        try? await TableDDLComposer.fetchDDL(
            for: table, using: driver, includesDependencies: false, schema: schema
        )
    }

    func getTableDDL(scope: DatabaseScope, table: String) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let ddl = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await TableDDLComposer.fetchDDL(
                for: table, using: driver, includesDependencies: false, schema: scope.schema
            )
        }
        return .object([
            "table": .string(table),
            "schema": scope.schema.map(JsonValue.string) ?? JsonValue.null,
            "ddl": .string(ddl)
        ])
    }

    func listIndexes(scope: DatabaseScope, table: String?) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schema = scope.schema
        let payload = try await DatabaseManager.shared.withMetadataDriver(
            scope: scope,
            workload: table == nil ? .bulk : .interactive
        ) { driver in
            try await MCPConnectionBridge.indexEntries(using: driver, schema: schema, table: table)
        }
        return .object([
            "database": .string(scope.database),
            "schema": scope.schema.map(JsonValue.string) ?? JsonValue.null,
            "tables": .array(payload)
        ])
    }

    static func indexEntries(using driver: DatabaseDriver, schema: String?, table: String?) async throws -> [JsonValue] {
        let targets: [String]
        let bulkIndexes: [CatalogName: [IndexInfo]]?
        if let table {
            targets = [table]
            bulkIndexes = nil
        } else {
            targets = try await driver.fetchTables(schema: schema).map(\.name).sorted()
            bulkIndexes = try await schemaIndexes(using: driver, schema: schema)
        }
        var entries: [JsonValue] = []
        for target in targets {
            let indexes: [IndexInfo]
            if let bulkIndexes {
                indexes = bulkIndexes[CatalogName(target)] ?? []
            } else {
                indexes = (try? await driver.fetchIndexes(table: target, schema: schema)) ?? []
            }
            guard !indexes.isEmpty else { continue }
            entries.append(.object([
                "table": .string(target),
                "indexes": .array(indexes.map(MCPConnectionBridge.encode(index:)))
            ]))
        }
        return entries
    }

    // Nil sends the caller to the per-table reads: the driver has no single-query form, or it failed, which a schema
    // holding two names Swift's String equates makes it do.
    private static func schemaIndexes(using driver: DatabaseDriver, schema: String?) async throws -> [CatalogName: [IndexInfo]]? {
        guard let plugin = CompareMetadataService.pluginDriver(from: driver), plugin.providesBulkIndexFetch else {
            return nil
        }
        do {
            let indexes = try await plugin.fetchAllIndexes(schema: schema ?? plugin.currentSchema)
            return indexes.keyedByCatalogName.mapValues { $0.map(IndexInfo.init) }
        } catch let cancellation as CancellationError {
            throw cancellation
        } catch {
            logger.warning("Bulk index fetch failed: \(error.publicLogShape, privacy: .public)")
            return nil
        }
    }

    func listForeignKeys(scope: DatabaseScope, table: String?) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schema = scope.schema
        let entries = try await DatabaseManager.shared.withMetadataDriver(
            scope: scope,
            workload: table == nil ? .bulk : .interactive
        ) { driver in
            if let table {
                let keys = try await driver.fetchForeignKeys(table: table, schema: schema)
                return [CatalogName(table): keys]
            }
            let names = try await driver.fetchTables(schema: schema).map(\.name)
            return try await driver.fetchForeignKeys(forTables: names, schema: schema)
        }

        let payload: [JsonValue] = entries.keys.sorted().compactMap { key in
            guard let keys = entries[key], !keys.isEmpty else { return nil }
            return .object([
                "table": .string(key.text),
                "foreign_keys": .array(keys.map(MCPConnectionBridge.encode(foreignKey:)))
            ])
        }
        return .object([
            "database": .string(scope.database),
            "schema": scope.schema.map(JsonValue.string) ?? JsonValue.null,
            "tables": .array(payload)
        ])
    }

    /// A nil table asks for the whole schema, which is what the sidebar's Triggers section shows.
    /// Every entry carries its own table either way, so one reader can handle both answers.
    func listTriggers(scope: DatabaseScope, table: String?) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schema = scope.schema
        let triggers = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            if let table {
                return try await driver.fetchTriggers(table: table, schema: schema)
            }
            return try await driver.fetchAllTriggers(schema: schema)
        }
        let payload = triggers
            .sorted { ($0.table ?? "", $0.name) < ($1.table ?? "", $1.name) }
            .map { trigger -> JsonValue in
                var fields: [String: JsonValue] = [
                    "name": .string(trigger.name),
                    "timing": .string(trigger.timing),
                    "event": .string(trigger.event),
                    "statement": .string(trigger.statement)
                ]
                if let owningTable = trigger.table ?? table {
                    fields["table"] = .string(owningTable)
                }
                if let triggerSchema = trigger.schema {
                    fields["schema"] = .string(triggerSchema)
                }
                if let orientation = trigger.orientation {
                    fields["orientation"] = .string(orientation)
                }
                if let definition = trigger.definition {
                    fields["definition"] = .string(definition)
                }
                if let enabled = trigger.enabled {
                    fields["is_enabled"] = .bool(enabled)
                }
                return .object(fields)
            }
        var result: [String: JsonValue] = ["triggers": .array(payload)]
        if let table {
            result["table"] = .string(table)
        }
        return .object(result)
    }

    func getViewDefinition(scope: DatabaseScope, view: String) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let (definition, warning) = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            do {
                return (try await driver.fetchViewDefinition(view: view, schema: scope.schema), String?.none)
            } catch PluginObjectSourceError.notForEditor(let definition, let reason) {
                return (definition, reason)
            }
        }
        var result: [String: JsonValue] = [
            "view": .string(view),
            "schema": scope.schema.map(JsonValue.string) ?? JsonValue.null,
            "definition": .string(definition)
        ]
        result["warning"] = warning.map(JsonValue.string)
        return .object(result)
    }

    func listRoutines(scope: DatabaseScope, kind: String?) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schema = scope.schema
        let routines = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            let all = try await driver.fetchRoutines(schema: schema)
            guard let kind else { return all }
            return all.filter { $0.kind.rawValue.lowercased() == kind.lowercased() }
        }
        let payload = routines
            .sorted { $0.qualifiedName < $1.qualifiedName }
            .map { routine -> JsonValue in
                var fields: [String: JsonValue] = [
                    "name": .string(routine.name),
                    "kind": .string(routine.kind.rawValue),
                    "qualified_name": .string(routine.qualifiedName)
                ]
                if let schema = routine.schema {
                    fields["schema"] = .string(schema)
                }
                if let signature = routine.argumentSignature {
                    fields["signature"] = .string(signature)
                }
                if let returnType = routine.returnType {
                    fields["return_type"] = .string(returnType)
                }
                if let language = routine.language {
                    fields["language"] = .string(language)
                }
                return .object(fields)
            }
        return .object(["routines": .array(payload)])
    }

    func listUserDefinedTypes(scope: DatabaseScope, kind: String?) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schema = scope.schema
        let types = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            let all = try await driver.fetchUserDefinedTypes(schema: schema)
            guard let kind else { return all }
            return all.filter { $0.kind.rawValue == kind }
        }
        let payload = types
            .sorted { $0.qualifiedName < $1.qualifiedName }
            .map { type -> JsonValue in
                var fields: [String: JsonValue] = [
                    "name": .string(type.name),
                    "kind": .string(type.kind.rawValue),
                    "qualified_name": .string(type.qualifiedName)
                ]
                if let schema = type.schema {
                    fields["schema"] = .string(schema)
                }
                if !type.enumLabels.isEmpty {
                    fields["labels"] = .array(type.enumLabels.map(JsonValue.string))
                }
                if !type.fields.isEmpty {
                    fields["fields"] = .array(type.fields.map {
                        .object(["name": .string($0.name), "type": .string($0.type)])
                    })
                }
                if let baseType = type.baseType {
                    fields["base_type"] = .string(baseType)
                }
                if let definition = type.definition {
                    fields["definition"] = .string(definition)
                }
                return .object(fields)
            }
        return .object(["types": .array(payload)])
    }

    func listPartitions(scope: DatabaseScope, table: String) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let schema = scope.schema
        let partitions = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await driver.fetchPartitionDetails(table: table, schema: schema)
        }
        return .object([
            "table": .string(table),
            "partitions": .array(partitions.map(Self.encode(partition:)))
        ])
    }

    func tableMetadata(scope: DatabaseScope, table: String) async throws -> JsonValue {
        try await ensureConnected(scope.connectionId)
        let metadata = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await driver.fetchTableMetadata(tableName: table, schema: scope.schema)
        }
        var fields: [String: JsonValue] = ["table": .string(metadata.tableName)]
        if let value = metadata.dataSize { fields["data_size_bytes"] = .int(Int(value)) }
        if let value = metadata.indexSize { fields["index_size_bytes"] = .int(Int(value)) }
        if let value = metadata.totalSize { fields["total_size_bytes"] = .int(Int(value)) }
        if let value = metadata.avgRowLength { fields["average_row_length"] = .int(Int(value)) }
        if let value = metadata.rowCount { fields["row_count"] = .int(Int(value)) }
        if let value = metadata.comment { fields["comment"] = .string(value) }
        if let value = metadata.engine { fields["engine"] = .string(value) }
        if let value = metadata.collation { fields["collation"] = .string(value) }
        if let value = metadata.createTime { fields["created_at"] = .string(Self.iso8601.withLockUnchecked { $0.string(from: value) }) }
        if let value = metadata.updateTime { fields["updated_at"] = .string(Self.iso8601.withLockUnchecked { $0.string(from: value) }) }
        return .object(fields)
    }

    func databaseMetadata(connectionId: UUID, database: String?) async throws -> JsonValue {
        try await ensureConnected(connectionId)
        let scope = await MainActor.run { DatabaseManager.shared.browseScope(for: connectionId) }
        guard let scope else {
            throw DatabaseAccessError.notConnected(connectionId)
        }
        let metadata = try await DatabaseManager.shared.withMetadataDriver(
            scope: scope,
            workload: .bulk
        ) { driver in
            if let database {
                return [try await driver.fetchDatabaseMetadata(database)]
            }
            return try await driver.fetchAllDatabaseMetadata()
        }
        let payload = metadata
            .sorted { $0.name < $1.name }
            .map { entry -> JsonValue in
                var fields: [String: JsonValue] = [
                    "name": .string(entry.name),
                    "is_system_database": .bool(entry.isSystemDatabase)
                ]
                if let count = entry.tableCount { fields["table_count"] = .int(count) }
                if let size = entry.sizeBytes { fields["size_bytes"] = .int(Int(size)) }
                return .object(fields)
            }
        return .object(["databases": .array(payload)])
    }

    static func sortedTables(_ tables: [TableInfo]) -> [TableInfo] {
        tables.sorted { lhs, rhs in
            let lhsSchema = lhs.schema ?? ""
            let rhsSchema = rhs.schema ?? ""
            if lhsSchema != rhsSchema { return lhsSchema < rhsSchema }
            if lhs.name != rhs.name { return lhs.name < rhs.name }
            return lhs.type.rawValue < rhs.type.rawValue
        }
    }

    static func encode(table: TableInfo, rowCount: Int?) -> JsonValue {
        var fields: [String: JsonValue] = [
            "name": .string(table.name),
            "type": .string(table.type.rawValue)
        ]
        if let schema = table.schema, !schema.isEmpty {
            fields["schema"] = .string(schema)
        }
        if let comment = table.comment, !comment.isEmpty {
            fields["comment"] = .string(comment)
        }
        if let rowCount {
            fields["row_count"] = .int(rowCount)
        }
        if let partitionCount = table.partitionCount {
            fields["partition_count"] = .int(partitionCount)
        }
        return .object(fields)
    }

    /// `type` stays required, in the same vocabulary `list_tables` uses. This tool used to encode
    /// its partitions with the table encoder, so a client that reads `partitions[].type` predates
    /// the richer fields and must keep working. A partition that is not a relation has no table
    /// type of its own and reports `PARTITION`.
    static func encode(partition: PartitionInfo) -> JsonValue {
        var fields: [String: JsonValue] = [
            "name": .string(partition.name),
            "type": .string(partition.relationType?.rawValue ?? "PARTITION"),
            "is_separate_relation": .bool(partition.isSeparateRelation)
        ]
        if let schema = partition.schema, !schema.isEmpty {
            fields["schema"] = .string(schema)
        }
        if let bound = partition.bound, !bound.isEmpty {
            fields["bound"] = .string(bound)
        }
        if let position = partition.ordinalPosition {
            fields["ordinal_position"] = .int(position)
        }
        if let rowCount = partition.rowCount {
            fields["row_count"] = .int(rowCount)
        }
        if partition.isSubpartitioned {
            fields["is_subpartitioned"] = .bool(true)
        }
        if let parent = partition.parentPartitionName, !parent.isEmpty {
            fields["parent_partition"] = .string(parent)
        }
        return .object(fields)
    }

    static func encode(column: ColumnInfo) -> JsonValue {
        var fields: [String: JsonValue] = [
            "name": .string(column.name),
            "data_type": .string(column.dataType),
            "is_nullable": .bool(column.isNullable),
            "is_primary_key": .bool(column.isPrimaryKey),
            "is_generated": .bool(column.isGenerated)
        ]
        if let value = column.defaultValue { fields["default_value"] = .string(value) }
        if let value = column.extra, !value.isEmpty { fields["extra"] = .string(value) }
        if let value = column.comment, !value.isEmpty { fields["comment"] = .string(value) }
        if let values = column.allowedValues, !values.isEmpty {
            fields["allowed_values"] = .array(values.map { .string($0) })
        }
        if let expression = column.generationExpression, !expression.isEmpty {
            fields["generation_expression"] = .string(expression)
        }
        if let kind = column.generationKind {
            fields["generation_kind"] = .string(kind.rawValue)
        }
        return .object(fields)
    }

    static func encode(checkConstraint: CheckConstraintInfo) -> JsonValue {
        var fields: [String: JsonValue] = [
            "name": .string(checkConstraint.name),
            "expression": .string(checkConstraint.expression),
            "is_validated": .bool(checkConstraint.isValidated)
        ]
        if !checkConstraint.columns.isEmpty {
            fields["columns"] = .array(checkConstraint.columns.map { .string($0) })
        }
        return .object(fields)
    }

    static func encode(index: IndexInfo) -> JsonValue {
        var fields: [String: JsonValue] = [
            "name": .string(index.name),
            "columns": .array(index.columns.map { .string($0) }),
            "is_unique": .bool(index.isUnique),
            "is_primary": .bool(index.isPrimary),
            "is_valid": .bool(index.isValid),
            "type": .string(index.type)
        ]
        if let whereClause = index.whereClause, !whereClause.isEmpty {
            fields["where_clause"] = .string(whereClause)
        }
        if let expressions = index.expressions, !expressions.isEmpty {
            fields["expressions"] = .array(expressions.map { .string($0) })
        }
        if let includedColumns = index.includedColumns, !includedColumns.isEmpty {
            fields["included_columns"] = .array(includedColumns.map { .string($0) })
        }
        return .object(fields)
    }

    static func encode(foreignKey: ForeignKeyInfo) -> JsonValue {
        var fields: [String: JsonValue] = [
            "name": .string(foreignKey.name),
            "column": .string(foreignKey.column),
            "referenced_table": .string(foreignKey.referencedTable),
            "referenced_column": .string(foreignKey.referencedColumn),
            "on_delete": .string(foreignKey.onDelete),
            "on_update": .string(foreignKey.onUpdate)
        ]
        if let schema = foreignKey.referencedSchema {
            fields["referenced_schema"] = .string(schema)
        }
        return .object(fields)
    }
}
