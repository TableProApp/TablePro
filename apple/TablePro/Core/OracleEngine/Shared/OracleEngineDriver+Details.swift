import Foundation
import TableProFFI
import TableProPluginKit

// Reads that take a whole schema at once, and what Oracle's catalog has besides tables and columns.
nonisolated extension OracleEngineDriver {
    // MARK: - Databases

    func fetchAllDatabaseMetadata() async throws -> [PluginDatabaseMetadata] {
        try await call { try await $0.schemaSummaries(cancel: $1) }.map(Self.databaseMetadata)
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        try await fetchAllDatabaseMetadata().first { $0.name == database } ?? PluginDatabaseMetadata(name: database)
    }

    static func databaseMetadata(_ summary: EngineSchemaSummary) -> PluginDatabaseMetadata {
        PluginDatabaseMetadata(
            name: summary.name,
            tableCount: Int(clamping: summary.tables),
            sizeBytes: summary.bytes.map { Int64(clamping: $0) }
        )
    }

    // MARK: - Columns and keys

    var fetchesAllColumnsInOneRequest: Bool { true }
    var providesBulkForeignKeyFetch: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        let schema = effectiveSchema(schema)
        let tables = try await call { try await $0.schemaColumns(schema: schema, cancel: $1) }
        return try Self.byTable(tables.map { ($0.table, $0.columns.map(Self.columnInfo)) })
    }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        let schema = effectiveSchema(schema)
        let tables = try await call { try await $0.schemaForeignKeys(schema: schema, cancel: $1) }
        return try Self.byTable(tables.map { ($0.table, $0.foreignKeys.flatMap(Self.foreignKeyInfo)) })
    }

    // Two names Swift takes for one String would put a table's columns under another's.
    static func byTable<Element>(_ tables: [(name: String, values: [Element])]) throws -> [String: [Element]] {
        var values: [String: [Element]] = [:]
        for table in tables where values.updateValue(table.values, forKey: table.name) != nil {
            throw PluginCatalogNameCollision(name: table.name)
        }
        return values
    }

    // MARK: - Triggers

    // By the schema of the table, where a whole schema is read by the owner of the trigger. They differ for a trigger on
    // another schema's table, so a comparison can't take one for the other.
    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo] {
        try await triggers(.onTable(table: tableName(table, schema: schema)))
    }

    var providesBulkTriggerFetch: Bool { false }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        try await triggers(.ownedBy(schema: effectiveSchema(named(schema))))
    }

    private func triggers(_ scope: EngineTriggerScope) async throws -> [PluginTriggerInfo] {
        try await call { try await $0.triggers(scope: scope, cancel: $1) }.map(Self.triggerInfo)
    }

    static func triggerInfo(_ trigger: EngineTriggerSummary) -> PluginTriggerInfo {
        PluginTriggerInfo(
            name: trigger.name,
            table: tableName(of: trigger.target),
            schema: trigger.schema,
            timing: timing(trigger.timing),
            event: trigger.events,
            orientation: trigger.timing == .compound ? nil : (trigger.forEachRow ? "ROW" : "STATEMENT"),
            statement: trigger.definition ?? "",
            definition: trigger.definition,
            enabled: trigger.enabled,
            attributes: trigger.condition.map { [PluginObjectAttribute(label: "When", value: $0)] } ?? []
        )
    }

    private static func tableName(of target: EngineTriggerTarget) -> String? {
        switch target {
        case .relation(let table): table.name
        case .schema, .database: nil
        }
    }

    private static func timing(_ timing: EngineTriggerTiming) -> String {
        switch timing {
        case .before: "BEFORE"
        case .after: "AFTER"
        case .insteadOf: "INSTEAD OF"
        case .compound: "COMPOUND"
        }
    }

    // MARK: - Partitions

    func fetchPartitionDetails(table: String, schema: String?) async throws -> [PluginPartitionInfo] {
        let table = tableName(table, schema: schema)
        return Self.partitions(try await call { try await $0.partitions(table: table, cancel: $1) })
    }

    // A partition is a segment of one table, with no schema or name to open, drop or rename.
    static func partitions(_ partitions: [EnginePartition]) -> [PluginPartitionInfo] {
        let divided = Set(partitions.compactMap(\.parent))
        return partitions.map { partition in
            PluginPartitionInfo(
                name: partition.name,
                ordinalPosition: Int(clamping: partition.position),
                rowCount: partition.rows.map { Int(clamping: $0) },
                relationType: nil,
                isSubpartitioned: partition.parent == nil && divided.contains(partition.name),
                parentPartitionName: partition.parent
            )
        }
    }

    func named(_ schema: String?) -> String? {
        schema?.isEmpty == false ? schema : nil
    }
}
