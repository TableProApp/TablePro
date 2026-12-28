import Foundation
@testable import TableProModels
@testable import TableProPluginKit
import Testing

@Suite("QueryResult Mapping Tests")
struct QueryResultMappingTests {
    @Test("Maps PluginQueryResult to QueryResult")
    func mapPluginQueryResult() {
        let plugin = PluginQueryResult(
            columns: ["id", "name", "email"],
            columnTypeNames: ["INTEGER", "VARCHAR", "VARCHAR"],
            rows: [["1", "Alice", "alice@test.com"], ["2", "Bob", nil]],
            rowsAffected: 0,
            executionTime: 0.042,
            isTruncated: false,
            statusMessage: "OK"
        )

        let result = QueryResult(from: plugin)

        #expect(result.columns.count == 3)
        #expect(result.columns[0].name == "id")
        #expect(result.columns[0].typeName == "INTEGER")
        #expect(result.columns[0].ordinalPosition == 0)
        #expect(result.columns[2].name == "email")
        #expect(result.columns[2].ordinalPosition == 2)
        #expect(result.rows.count == 2)
        #expect(result.rows[1][2] == nil)
        #expect(result.executionTime == 0.042)
        #expect(result.statusMessage == "OK")
    }

    @Test("PluginCellValue rows convert to legacy strings (null, text, bytes as hex)")
    func mapsCellValuesToLegacyStrings() {
        let plugin = PluginQueryResult(
            columns: ["t", "n", "b"],
            columnTypeNames: ["TEXT", "TEXT", "BLOB"],
            rows: [[.text("hi"), .null, .bytes(Data([0xAB, 0xCD]))]],
            rowsAffected: 0,
            executionTime: 0
        )

        let result = QueryResult(from: plugin)

        #expect(result.rows[0][0] == "hi")
        #expect(result.rows[0][1] == nil)
        #expect(result.rows[0][2] == "ABCD")
    }

    @Test("Maps PluginTableInfo to TableInfo")
    func mapPluginTableInfo() {
        let tablePlugin = PluginTableInfo(name: "users", type: "TABLE", rowCount: 1_000)
        let table = TableInfo(from: tablePlugin)
        #expect(table.name == "users")
        #expect(table.type == .table)
        #expect(table.rowCount == 1_000)

        let viewPlugin = PluginTableInfo(name: "active_users", type: "VIEW")
        let view = TableInfo(from: viewPlugin)
        #expect(view.type == .view)

        let matViewPlugin = PluginTableInfo(name: "summary", type: "MATERIALIZED VIEW")
        let matView = TableInfo(from: matViewPlugin)
        #expect(matView.type == .materializedView)

        /// An external table reads rows from outside the database and refuses INSERT, measured as
        /// ERROR 1235 on OceanBase CE 4.4.2.1, so it must not arrive as a row-editable kind.
        let externalPlugin = PluginTableInfo(name: "ext_csv", type: "EXTERNAL TABLE")
        let external = TableInfo(from: externalPlugin)
        #expect(external.type == .externalTable)
        #expect(!external.type.allowsRowEditing)
    }

    @Test("A foreign table keeps its kind, in either spelling, and offers no Truncate or Drop Table")
    func mapPluginForeignTable() {
        let listed = TableInfo(from: PluginTableInfo(name: "ft", type: "FOREIGN TABLE"))
        let informationSchema = TableInfo(from: PluginTableInfo(name: "ft", type: "FOREIGN"))

        #expect(listed.type == .foreignTable)
        #expect(informationSchema.type == .foreignTable)
        #expect(!listed.type.allowsTruncate)
        #expect(!listed.type.allowsDrop)
        #expect(listed.type.allowsRowEditing)
        #expect(listed.type.listSection == .tables)
    }

    @Test("Maps PluginColumnInfo to ColumnInfo")
    func mapPluginColumnInfo() {
        let plugin = PluginColumnInfo(
            name: "email",
            dataType: "VARCHAR(255)",
            isNullable: false,
            isPrimaryKey: false,
            defaultValue: nil,
            comment: "User email"
        )
        let col = ColumnInfo(from: plugin, ordinalPosition: 2)
        #expect(col.name == "email")
        #expect(col.typeName == "VARCHAR(255)")
        #expect(col.isNullable == false)
        #expect(col.comment == "User email")
        #expect(col.ordinalPosition == 2)
    }

    @Test("A ClickHouse enum column keeps the labels the plugin read")
    func mapPluginEnumLabels() {
        let status = ColumnInfo(
            from: PluginColumnInfo(
                name: "status",
                dataType: "Enum8('new' = 1, 'paid' = 2)",
                isNullable: false,
                allowedValues: ["new", "paid"]
            )
        )

        #expect(status.allowedValues == ["new", "paid"])
        #expect(!status.isServerOwned)
    }

    @Test("An always identity refuses written values; a by-default identity stays writable")
    func mapPluginIdentityKinds() {
        let always = ColumnInfo(
            from: PluginColumnInfo(name: "ID", dataType: "NUMBER", isNullable: false, identityKind: .always)
        )
        let byDefault = ColumnInfo(
            from: PluginColumnInfo(name: "SEQ", dataType: "NUMBER", isNullable: false, identityKind: .byDefault)
        )

        #expect(always.isAutoIncrement && always.rejectsWrittenValues && always.isServerOwned)
        #expect(!always.isGenerated)
        #expect(byDefault.isAutoIncrement)
        #expect(!byDefault.rejectsWrittenValues && !byDefault.isServerOwned)
    }

    @Test("A virtual column is generated, not an identity")
    func mapPluginVirtualColumn() {
        let total = ColumnInfo(from: PluginColumnInfo(name: "TOTAL", dataType: "NUMBER", isGenerated: true))

        #expect(total.isGenerated && total.isServerOwned)
        #expect(!total.rejectsWrittenValues && !total.isAutoIncrement)
    }

    @Test("A row of only defaults names the first column that is not computed, an always identity included")
    func defaultsRowColumn() {
        let identity = ColumnInfo(name: "ID", typeName: "NUMBER", isAutoIncrement: true, rejectsWrittenValues: true)
        let virtual = ColumnInfo(name: "TOTAL", typeName: "NUMBER", isGenerated: true)
        let note = ColumnInfo(name: "NOTE", typeName: "VARCHAR2")

        #expect([virtual, identity].defaultsRowColumn == "ID")
        #expect([virtual, note, identity].defaultsRowColumn == "NOTE")
        #expect([virtual].defaultsRowColumn == nil)
    }

    @Test("Maps PluginIndexInfo to IndexInfo")
    func mapPluginIndexInfo() {
        let plugin = PluginIndexInfo(
            name: "idx_email",
            columns: ["email"],
            isUnique: true,
            isPrimary: false,
            type: "BTREE"
        )
        let index = IndexInfo(from: plugin)
        #expect(index.name == "idx_email")
        #expect(index.columns == ["email"])
        #expect(index.isUnique)
        #expect(!index.isPrimary)
        #expect(index.includedColumns.isEmpty)
        #expect(index.whereClause == nil)
    }

    @Test("An index keeps its INCLUDE columns and its predicate apart from its key")
    func mapPluginIndexInfoIncludeAndPredicate() {
        let plugin = PluginIndexInfo(
            name: "t_include_partial",
            columns: ["a", "lower(email)"],
            isUnique: true,
            type: "BTREE",
            whereClause: "(a > 0)",
            expressions: ["lower(email)"],
            includedColumns: ["b"],
            ddlMethodAndKeys: nil,
            ddlWhereClause: nil
        )
        let index = IndexInfo(from: plugin)
        #expect(index.columns == ["a", "lower(email)"])
        #expect(index.includedColumns == ["b"])
        #expect(index.whereClause == "(a > 0)")
    }

    @Test("Maps PluginForeignKeyInfo to ForeignKeyInfo")
    func mapPluginForeignKeyInfo() {
        let plugin = PluginForeignKeyInfo(
            name: "fk_user",
            column: "user_id",
            referencedTable: "users",
            referencedColumn: "id",
            referencedSchema: "other_schema",
            onDelete: "CASCADE",
            onUpdate: "NO ACTION"
        )
        let fk = ForeignKeyInfo(from: plugin)
        #expect(fk.name == "fk_user")
        #expect(fk.column == "user_id")
        #expect(fk.referencedTable == "users")
        #expect(fk.referencedSchema == "other_schema")
        #expect(fk.onDelete == "CASCADE")
    }

    @Test("A column `SELECT *` leaves out stays marked, and a driver that says nothing leaves it unmarked")
    func invisibleColumnMapping() {
        var plugin = PluginColumnInfo(name: "my_row_id", dataType: "BIGINT")
        #expect(!ColumnInfo(from: plugin).isInvisible)
        plugin.isInvisible = true
        #expect(ColumnInfo(from: plugin).isInvisible)
        #expect(ColumnInfo(from: plugin).withAllowedValues(["a"]).isInvisible)
    }
}
