import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class SchemaQualifyingDriver: PluginDriverStub, @unchecked Sendable {
    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { true }
    var currentSchema: String? { "session" }

    private func qualified(_ table: String, _ schema: String?) -> String {
        "\(schema ?? "session").\(table)"
    }

    func generateCreateTableStatements(definition: PluginCreateTableDefinition, schema: String?) -> [String]? {
        ["CREATE TABLE \(qualified(definition.tableName, schema))"]
            + definition.indexes.map { "CREATE INDEX \($0.schema.map { "\($0)." } ?? "")\($0.name)" }
    }

    func generateAddColumnSQL(table: String, schema: String?, column: PluginColumnDefinition) -> String? {
        "ALTER TABLE \(qualified(table, schema)) ADD \(column.name)"
    }

    func generateAddIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        "CREATE INDEX \(index.schema.map { "\($0)." } ?? "")\(index.name) ON \(qualified(table, schema))"
    }

    func generateDropIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        "DROP INDEX \(index.schema.map { "\($0)." } ?? "")\(index.name)"
    }
}

struct SchemaSyncTargetSchemaTests {
    private let driver = SchemaQualifyingDriver()

    @Test("Create and alter name the target's schema, not the source snapshot's or the session's")
    func statementsNameTheTargetSchema() throws {
        let builder = SchemaSyncScriptBuilder(targetDriver: driver, targetDatabaseType: .postgresql, targetSchema: "archive")
        let source = TableStructureSnapshot(
            name: "orders", schema: "sales", columns: [TestFixtures.makeEditableColumn(isPrimaryKey: true)]
        )
        let statements = try builder.build(
            operations: [
                .createTable(source),
                .alterTable(
                    name: "customers", schema: "sales",
                    changes: [.addColumn(TestFixtures.makeEditableColumn(name: "note", dataType: "TEXT"))]
                )
            ],
            foreignKeysByTable: [:]
        )

        let sql = statements.map(\.sql)
        #expect(sql == ["CREATE TABLE archive.orders", "ALTER TABLE archive.customers ADD note"])
    }

    @Test("An index kept in another schema than its table is written beside the target table")
    func indexLeavesItsSchemaBehind() throws {
        var index = TestFixtures.makeEditableIndex(name: "ix", columns: ["note"])
        index.schema = "joe"
        let columns = [TestFixtures.makeEditableColumn(name: "note", dataType: "TEXT")]
        let source = TableStructureSnapshot(name: "orders", schema: "sales", columns: columns, indexes: [index])
        let target = TableStructureSnapshot(name: "orders", schema: "archive", columns: columns)
        let changes = StructureDiffEngine().indexChanges(source: source, target: target).changes
        let builder = SchemaSyncScriptBuilder(targetDriver: driver, targetDatabaseType: .oracle, targetSchema: "archive")

        #expect(try builder.build(operations: [.createTable(source)], foreignKeysByTable: [:]).map(\.sql) == [
            "CREATE TABLE archive.orders", "CREATE INDEX ix",
        ])
        #expect(try builder.build(
            operations: [.alterTable(name: "orders", schema: "archive", changes: changes)], foreignKeysByTable: [:]
        ).map(\.sql) == ["CREATE INDEX ix ON archive.orders"])
    }

    @Test("An index the target keeps in another schema is dropped and edited there")
    func indexIsDroppedWhereItIs() throws {
        var index = TestFixtures.makeEditableIndex(name: "ix", columns: ["note"])
        index.schema = "joe"
        let table = TableStructureSnapshot(name: "orders", schema: "archive", columns: [], indexes: [index])
        let empty = TableStructureSnapshot(name: "orders", schema: "archive", columns: [])
        let changes = StructureDiffEngine().indexChanges(source: empty, target: table).changes
        guard case .deleteIndex(let dropped)? = changes.first else {
            Issue.record("expected the index to be dropped")
            return
        }
        #expect(dropped.schema == "joe")

        var edited = index
        edited.columns = ["note", "id"]
        let sql = try SchemaStatementGenerator(tableName: "orders", schema: "archive", pluginDriver: driver)
            .generate(changes: [.modifyIndex(old: index, new: edited)]).map(\.sql)
        #expect(sql == ["DROP INDEX joe.ix;", "CREATE INDEX joe.ix ON archive.orders;"])
    }

    @Test("A Structure save names its scope's schema")
    func generatorNamesItsSchema() throws {
        let generator = SchemaStatementGenerator(tableName: "orders", schema: "sales", pluginDriver: driver)
        let sql = try generator.generate(changes: [
            .addColumn(TestFixtures.makeEditableColumn(name: "note", dataType: "TEXT")),
            .addIndex(TestFixtures.makeEditableIndex(name: "orders_note", columns: ["note"]))
        ]).map(\.sql)

        #expect(sql == ["ALTER TABLE sales.orders ADD note;", "CREATE INDEX orders_note ON sales.orders;"])
    }
}
