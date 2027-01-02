//
//  ReplicaIdentity.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// The indexes PostgreSQL uses as replica identity, on a table and on its partitions. Dropping one leaves its table
// without, and nothing sets it again on the index that takes its place.
struct ReplicaIdentity: Equatable, Sendable {
    struct Index: Equatable, Sendable {
        let name: String
        let schema: String
        let table: String
        // False for the part of it on a partition, whose name the server makes up each time.
        let isOwn: Bool
    }

    struct Plan {
        var statement: SchemaStatement?
        var warning: String?
    }

    static func exists(on databaseType: DatabaseType) -> Bool {
        SQLTypeFamily.of(databaseType) == .postgres && ![.redshift, .cockroachdb].contains(databaseType)
    }

    let indexes: [Index]

    // Nil where the changes touch no index or the server has no replica identity, as before PostgreSQL 9.4.
    static func read(
        table: String,
        schema: String?,
        changes: [PluginSchemaOperation],
        driver: DatabaseDriver
    ) async throws -> ReplicaIdentity? {
        guard exists(on: driver.connection.type), changes.contains(where: replacesOrDropsIndex),
              let schema = schema ?? (driver as? SchemaSwitchable)?.currentSchema else { return nil }
        let support = try await driver.executeCatalogRead(query: """
            SELECT 1 FROM pg_catalog.pg_attribute
            WHERE attrelid = 'pg_catalog.pg_index'::pg_catalog.regclass AND attname = 'indisreplident'
            """)
        guard !support.rows.isEmpty else { return nil }
        let result = try await driver.executeCatalogRead(query: """
            WITH RECURSIVE tree(root, member) AS (
                SELECT i.indexrelid, i.indexrelid
                FROM pg_catalog.pg_index i
                JOIN pg_catalog.pg_class c ON c.oid = i.indrelid
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                WHERE n.nspname = '\(driver.escapeStringLiteral(schema))'
                  AND c.relname = '\(driver.escapeStringLiteral(table))'
                UNION ALL
                SELECT tree.root, h.inhrelid
                FROM tree
                JOIN pg_catalog.pg_inherits h ON h.inhparent = tree.member
            )
            SELECT r.relname, n.nspname, c.relname, CASE WHEN tree.root = tree.member THEN 'own' ELSE 'partition' END
            FROM tree
            JOIN pg_catalog.pg_index i ON i.indexrelid = tree.member AND i.indisreplident
            JOIN pg_catalog.pg_class c ON c.oid = i.indrelid AND c.relreplident = 'i'
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_class r ON r.oid = tree.root
            ORDER BY 4, 1, 2, 3
            """)
        return ReplicaIdentity(indexes: result.rows.compactMap { row in
            guard let name = row[safe: 0]?.asText, let schema = row[safe: 1]?.asText,
                  let table = row[safe: 2]?.asText else { return nil }
            return Index(name: name, schema: schema, table: table, isOwn: row[safe: 3]?.asText == "own")
        })
    }

    static func notNullColumns(table: String, schema: String, driver: DatabaseDriver) async throws -> Set<String> {
        let result = try await driver.executeCatalogRead(query: """
            SELECT a.attname
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = '\(driver.escapeStringLiteral(schema))'
              AND c.relname = '\(driver.escapeStringLiteral(table))'
              AND a.attnum > 0 AND NOT a.attisdropped AND a.attnotnull
            """)
        return Set(result.rows.compactMap { $0.first?.asText })
    }

    // What keeps the identity through a save: a statement after the save's own, in the same transaction.
    func plan(for staged: [SchemaChange], driver: DatabaseDriver) async throws -> Plan {
        let changes = SchemaStatementGenerator.replacingIndexesInPlace(staged)
        var plan = Plan()
        var warnings: [String] = []
        for change in changes {
            switch change {
            case .deleteIndex(let index):
                warnings += indexes.filter { $0.name == index.name }.map(Self.lossWarning)
            case .modifyIndex(let old, let new):
                let held = indexes.filter { $0.name == old.name }
                if let partition = held.first(where: { !$0.isOwn }) {
                    throw SchemaOperationRefusedError(reason: Self.partitionRefusal(partition, driver: driver))
                }
                guard let own = held.first else { continue }
                let required = Self.notNullColumns(
                    try await Self.notNullColumns(table: own.table, schema: own.schema, driver: driver), after: changes
                )
                guard Self.canBeIdentity(new, notNullColumns: required) else {
                    throw SchemaOperationRefusedError(reason: Self.refusal(own, driver: driver))
                }
                plan.statement = SchemaStatement(
                    sql: "ALTER TABLE ONLY \(Self.qualified(own, driver: driver)) "
                        + "REPLICA IDENTITY USING INDEX \(driver.quoteIdentifier(new.name));",
                    description: "Keep replica identity '\(new.name)'",
                    isDestructive: false
                )
            default:
                continue
            }
        }
        plan.warning = warnings.isEmpty ? nil : warnings.joined(separator: " ")
        return plan
    }

    static func canBeIdentity(_ index: EditableIndexDefinition, notNullColumns: Set<String>) -> Bool {
        index.isUnique && index.whereClause?.isEmpty != false && index.expressions.isEmpty
            && index.columns.allSatisfy(notNullColumns.contains)
    }

    static func notNullColumns(_ columns: Set<String>, after changes: [SchemaChange]) -> Set<String> {
        var gone: Set<String> = []
        var required: Set<String> = []
        for change in changes {
            switch change {
            case .modifyColumn(let old, let new):
                gone.insert(old.name)
                if !new.isNullable { required.insert(new.name) }
            case .deleteColumn(let column):
                gone.insert(column.name)
            case .addColumn(let column) where !column.isNullable:
                required.insert(column.name)
            case .modifyPrimaryKey(_, let new):
                required.formUnion(new)
            default:
                continue
            }
        }
        return columns.subtracting(gone).union(required)
    }

    static func changedRefusal(table: String) -> String {
        String(
            format: String(localized: "The replica identity of %@ changed on the server after these statements were written. Save again."),
            table
        )
    }

    private static func replacesOrDropsIndex(_ operation: PluginSchemaOperation) -> Bool {
        switch operation {
        case .modifyIndex, .dropIndex: true
        default: false
        }
    }

    private static func qualified(_ index: Index, driver: DatabaseDriver) -> String {
        "\(driver.quoteIdentifier(index.schema)).\(driver.quoteIdentifier(index.table))"
    }

    private static func refusal(_ index: Index, driver: DatabaseDriver) -> String {
        String(
            format: String(localized: """
                Index %1$@ is the table's replica identity, and the changed index can't be: it has to be unique, without a \
                condition or an expression, on columns that are NOT NULL. Set another replica identity in SQL first, such as %2$@.
                """),
            index.name, "ALTER TABLE \(qualified(index, driver: driver)) REPLICA IDENTITY FULL"
        )
    }

    private static func partitionRefusal(_ index: Index, driver: DatabaseDriver) -> String {
        String(
            format: String(localized: """
                Index %1$@ is also the replica identity of partition %2$@. Changing it here would lose that, so set another \
                one in SQL first, such as %3$@.
                """),
            index.name, index.table, "ALTER TABLE \(qualified(index, driver: driver)) REPLICA IDENTITY FULL"
        )
    }

    private static func lossWarning(_ index: Index) -> String {
        String(
            format: String(localized: """
                Index %1$@ is the replica identity of %2$@. Without one, UPDATE and DELETE fail on a published table until \
                you set one again.
                """),
            index.name, index.table
        )
    }
}
