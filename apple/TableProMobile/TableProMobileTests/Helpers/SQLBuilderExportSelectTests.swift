import Foundation
import TableProModels
import TableProQuery
import Testing
@testable import TableProMobile

struct SQLBuilderExportSelectTests {
    private let idFilter = [TableFilter(columnName: "id", filterOperator: .equal, value: "5")]
    private let sorted = SortState(columns: [SortColumn(name: "name", ascending: false)])

    @Test("A table export reads every row, with no page limit on any engine")
    func exportSelectHasNoPagination() {
        for type in [DatabaseType.postgresql, .mysql, .mssql, .oracle, .sqlite, .clickhouse] {
            let sql = SQLBuilder.buildExportSelect(table: "orders", schema: nil, type: type)
            #expect(!sql.contains("LIMIT"), "\(type.rawValue)")
            #expect(!sql.contains("FETCH"), "\(type.rawValue)")
            #expect(!sql.contains("OFFSET"), "\(type.rawValue)")
            #expect(!sql.contains("ROWNUM"), "\(type.rawValue)")
        }
        #expect(SQLBuilder.buildExportSelect(table: "orders", schema: "public", type: .postgresql)
            == "SELECT * FROM \"public\".\"orders\"")
    }

    @Test("The browser's filter and sort carry over, as the export of a filtered view")
    func exportSelectKeepsFilterAndSort() {
        #expect(SQLBuilder.buildExportSelect(
            table: "orders", schema: nil, type: .mssql, filters: idFilter, sortState: sorted
        ) == "SELECT * FROM [orders] WHERE ([id] = 5) ORDER BY [name] DESC")
    }

    @Test("A search narrows the export the way it narrows the page")
    func exportSelectKeepsSearch() {
        let columns = [ColumnInfo(name: "name", typeName: "text", ordinalPosition: 0)]
        let sql = SQLBuilder.buildExportSelect(
            table: "people", schema: nil, type: .postgresql, searchText: "ada", searchColumns: columns
        )
        #expect(sql.hasPrefix("SELECT * FROM \"people\" WHERE (CAST(\"name\" AS TEXT) ILIKE '%ada%'"))
    }

    @Test("Selected rows are read again by each one's whole key")
    func rowsSelectMatchesEveryKey() {
        let columns = [
            ColumnInfo(name: "tenant", typeName: "integer", isPrimaryKey: true, ordinalPosition: 0),
            ColumnInfo(name: "id", typeName: "integer", isPrimaryKey: true, ordinalPosition: 1)
        ]
        let sql = SQLBuilder.buildRowsSelect(
            table: "orders", schema: "public", type: .postgresql,
            keys: [[(column: "tenant", value: "1"), (column: "id", value: "7")], [(column: "tenant", value: "2"), (column: "id", value: "7")]],
            columns: columns, driver: MockDatabaseDriver()
        )
        #expect(sql == "SELECT * FROM \"public\".\"orders\" WHERE (\"tenant\" = 1 AND \"id\" = 7) OR (\"tenant\" = 2 AND \"id\" = 7)")
        #expect(SQLBuilder.buildRowsSelect(
            table: "orders", schema: nil, type: .postgresql, keys: [], columns: columns, driver: MockDatabaseDriver()
        ) == "SELECT * FROM \"orders\" WHERE 1 = 0")
    }

    @Test("Every export read names a MySQL table's invisible columns, with a format's own items after them")
    func exportSelectsNameInvisibleColumns() {
        let columns = [
            ColumnInfo(name: "my_row_id", typeName: "bigint", isPrimaryKey: true, ordinalPosition: 0, isInvisible: true),
            ColumnInfo(name: "name", typeName: "text", ordinalPosition: 1)
        ]
        #expect(SQLBuilder.buildExportSelect(
            table: "orders", schema: nil, type: .mysql, columns: columns, adding: ["1 AS a"]
        ) == "SELECT `my_row_id`, `name`, 1 AS a FROM `orders`")
        #expect(SQLBuilder.buildRowsSelect(
            table: "orders", schema: nil, type: .mysql, keys: [[(column: "my_row_id", value: "7")]],
            columns: columns, driver: MockDatabaseDriver()
        ) == "SELECT `my_row_id`, `name` FROM `orders` WHERE (`my_row_id` = 7)")
    }

    @Test("Every read of a MySQL table selects its FLOAT columns whole, last")
    func readsSelectWholeFloats() {
        let columns = [
            ColumnInfo(name: "f", typeName: "float", isPrimaryKey: true, ordinalPosition: 0),
            ColumnInfo(name: "price", typeName: "float(7,2)", ordinalPosition: 1)
        ]
        let whole = "`f` + 0e0 AS `tablepro_whole_float_f`"
        #expect(SQLBuilder.buildExportSelect(table: "t", schema: nil, type: .mysql, columns: columns)
            == "SELECT *, \(whole) FROM `t`")
        #expect(SQLBuilder.buildRowsSelect(
            table: "t", schema: nil, type: .mariadb, keys: [[(column: "f", value: "3.1415927")]],
            columns: columns, driver: MockDatabaseDriver()
        ) == "SELECT *, \(whole) FROM `t` WHERE (`f` = 3.1415927410125732)")
        #expect(SQLBuilder.buildSelect(table: "t", schema: nil, type: .tidb, columns: columns, limit: 5, offset: 0)
            == "SELECT *, \(whole) FROM `t` LIMIT 5 OFFSET 0")
        #expect(SQLBuilder.buildExportSelect(table: "t", schema: nil, type: .oceanbase, columns: columns) == "SELECT * FROM `t`")
        #expect(SQLBuilder.buildExportSelect(table: "t", schema: nil, type: .duckdb, columns: columns) == "SELECT * FROM \"t\"")
    }

    @Test("A table with an invisible column names every column before the whole FLOAT")
    func wholeFloatsFollowNamedColumns() {
        let columns = [
            ColumnInfo(name: "id", typeName: "int", ordinalPosition: 0, isInvisible: true),
            ColumnInfo(name: "a`b", typeName: "float unsigned", ordinalPosition: 1)
        ]
        #expect(SQLBuilder.everyColumn(columns, for: .mysql)
            == "`id`, `a``b`, `a``b` + 0e0 AS `tablepro_whole_float_a``b`")
    }

    @Test("Saving and deleting by a FLOAT key compare the stored value")
    func writesMatchAFloatKey() {
        let columns = [ColumnInfo(name: "f", typeName: "float", isPrimaryKey: true), ColumnInfo(name: "g", typeName: "float")]
        let key = [(column: "f", value: "0.1")]
        #expect(SQLBuilder.buildDelete(
            table: "t", schema: nil, type: .mysql, driver: MockDatabaseDriver(), primaryKeys: key, columns: columns
        ) == "DELETE FROM `t` WHERE `f` = 0.10000000149011612")
        #expect(SQLBuilder.buildUpdate(
            table: "t", schema: nil, type: .mysql, driver: MockDatabaseDriver(),
            changes: [(column: "g", value: "0.2")], primaryKeys: key, columns: columns
        ) == "UPDATE `t` SET `g` = '0.2' WHERE `f` = 0.10000000149011612")
    }
}
