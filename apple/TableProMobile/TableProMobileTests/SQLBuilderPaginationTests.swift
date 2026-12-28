import Foundation
import TableProDatabase
import TableProModels
import Testing

@testable import TableProMobile

// `LIMIT` is not portable. SQL Server takes OFFSET/FETCH only behind an ORDER BY, so it gets a filler. Oracle takes
// OFFSET/FETCH from 12c only: 11g answers ORA-00933, so its limit follows the connected server's release.
struct SQLBuilderPaginationTests {
    private static let oracle11 = OracleServerRelease(major: 11, update: 2)
    private static let oracle12 = OracleServerRelease(major: 12, update: 1)
    private static let oracle23 = OracleServerRelease(major: 23, update: 26)
    private static let empColumns = [
        ColumnInfo(name: "ID", typeName: "NUMBER", isPrimaryKey: true, ordinalPosition: 0),
        ColumnInfo(name: "NAME", typeName: "VARCHAR2", ordinalPosition: 1)
    ]
    private static let byID = SortState(columns: [SortColumn(name: "ID", ascending: true)])
    private static let idFilter = [TableFilter(columnName: "ID", filterOperator: .equal, value: "5")]

    private static func driver(_ release: OracleServerRelease) -> MockDatabaseDriver {
        let driver = MockDatabaseDriver()
        driver.oracleServerRelease = release
        return driver
    }

    @Test("SQL Server gets OFFSET/FETCH behind a filler ORDER BY")
    func mssqlUsesOffsetFetch() {
        let sql = SQLBuilder.leadingRows("SELECT * FROM [t]", limit: 1, type: .mssql)
        #expect(sql == "SELECT * FROM [t] ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 1 ROWS ONLY")
        #expect(!sql.contains("LIMIT"))
    }

    @Test("A caller's own order replaces the filler rather than stacking with it")
    func callerOrderReplacesTheFiller() {
        let sql = SQLBuilder.buildSelect(
            table: "t", schema: nil, type: .mssql, sortState: SortState(columns: [SortColumn(name: "id", ascending: true)]),
            limit: 10, offset: 20
        )
        #expect(sql == "SELECT * FROM [t] ORDER BY [id] ASC OFFSET 20 ROWS FETCH NEXT 10 ROWS ONLY")
    }

    @Test("A LIMIT engine gets LIMIT and OFFSET")
    func limitEnginesUseLimit() {
        #expect(SQLBuilder.leadingRows("SELECT * FROM t", limit: 1, type: .postgresql) == "SELECT * FROM t LIMIT 1 OFFSET 0")
        #expect(SQLBuilder.leadingRows("SELECT * FROM t", limit: 1, type: .mysql) == "SELECT * FROM t LIMIT 1 OFFSET 0")
        #expect(SQLBuilder.leadingRows("SELECT * FROM t", limit: 1, type: .sqlite) == "SELECT * FROM t LIMIT 1 OFFSET 0")
    }

    @Test("Every SQL type iOS ships limits rows in a form the engine can parse, Oracle's from no known release")
    func everyShippedTypeProducesAUsableLimit() {
        for type in IOSDriverFactory().supportedTypes() where type.speaksSQL {
            let sql = SQLBuilder.leadingRows("SELECT * FROM t", limit: 1, type: type)
            #expect(sql != "SELECT * FROM t", "\(type.rawValue) got no row limit")
            if type == .mssql {
                #expect(sql.contains("FETCH NEXT"), "SQL Server rejects LIMIT, so its limit must be OFFSET/FETCH")
            }
            if type == .oracle {
                #expect(sql.contains("ROWNUM"), "an unknown Oracle release may be 11g, which reads only ROWNUM")
                #expect(!sql.contains("FETCH"))
                #expect(!sql.contains("LIMIT"))
            }
        }
    }

    // An `ORDER BY 1` filler failed with ORA-22848 on a table whose first column is a LOB.
    @Test("Oracle 12c and later get the row limiting clause with no filler ORDER BY")
    func oracle12cUsesTheRowLimitingClause() {
        for release in [Self.oracle12, Self.oracle23] {
            let sql = SQLBuilder.buildSelect(
                table: "EMP", schema: "HR", type: .oracle, columns: Self.empColumns, oracleRelease: release,
                limit: 100, offset: 0
            )
            #expect(sql == "SELECT * FROM \"HR\".\"EMP\" FETCH FIRST 100 ROWS ONLY", "\(release.major)")
        }
    }

    @Test("Oracle 11g and an unknown release read the first page through ROWNUM")
    func oracle11gFirstPageUsesRownum() {
        for release in [Self.oracle11, nil] {
            let sql = SQLBuilder.buildSelect(
                table: "EMP", schema: "HR", type: .oracle, columns: Self.empColumns, oracleRelease: release,
                limit: 100, offset: 0
            )
            #expect(sql == "SELECT * FROM (SELECT * FROM \"HR\".\"EMP\") WHERE ROWNUM <= 100")
        }
    }

    @Test("A caller's own order leads Oracle 12c's OFFSET/FETCH")
    func oracle12cKeepsCallerOrder() {
        let sql = SQLBuilder.buildSelect(
            table: "EMP", schema: "HR", type: .oracle, columns: Self.empColumns, oracleRelease: Self.oracle12,
            sortState: Self.byID, limit: 10, offset: 20
        )
        #expect(sql == "SELECT * FROM \"HR\".\"EMP\" ORDER BY \"ID\" ASC OFFSET 20 ROWS FETCH NEXT 10 ROWS ONLY")
    }

    @Test("A later 11g page numbers the ordered rows and names the table's columns, so the row number stays out")
    func oracle11gLaterPageNamesTheColumns() {
        let sql = SQLBuilder.buildSelect(
            table: "EMP", schema: "HR", type: .oracle, columns: Self.empColumns, oracleRelease: Self.oracle11,
            sortState: Self.byID, limit: 10, offset: 20
        )
        #expect(sql == """
            SELECT "ID", "NAME" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" FROM \
            (SELECT "ID", "NAME" FROM "HR"."EMP" ORDER BY "ID" ASC) "tablepro_page" WHERE ROWNUM <= 30) \
            WHERE "tablepro_rn" > 20 ORDER BY "tablepro_rn"
            """)
    }

    @Test("A later 11g page with no columns read pages the table's ROWIDs instead")
    func oracle11gLaterPageWithoutColumns() {
        let sql = SQLBuilder.buildSelect(
            table: "EMP", schema: "HR", type: .oracle, oracleRelease: nil, limit: 10, offset: 20
        )
        #expect(sql.hasPrefix("SELECT \"tablepro_t\".* FROM \"HR\".\"EMP\" \"tablepro_t\""))
        #expect(sql.contains("ROWNUM <= 30"))
        #expect(!sql.contains("FETCH"))
        #expect(!sql.contains("OFFSET"))
    }

    @Test("An Oracle filtered page keeps its filter inside the row limit on every release")
    func oracleFilteredPage() {
        let firstOn11 = SQLBuilder.buildFilteredSelect(
            table: "EMP", schema: nil, type: .oracle, filters: Self.idFilter, logicMode: .and,
            columns: Self.empColumns, driver: Self.driver(Self.oracle11), limit: 10, offset: 0
        )
        #expect(firstOn11 == "SELECT * FROM (SELECT * FROM \"EMP\" WHERE \"ID\" = 5) WHERE ROWNUM <= 10")

        let laterOn12 = SQLBuilder.buildFilteredSelect(
            table: "EMP", schema: nil, type: .oracle, filters: Self.idFilter, logicMode: .and,
            columns: Self.empColumns, driver: Self.driver(Self.oracle12), sortState: Self.byID, limit: 10, offset: 20
        )
        #expect(laterOn12 == "SELECT * FROM \"EMP\" WHERE \"ID\" = 5 ORDER BY \"ID\" ASC OFFSET 20 ROWS FETCH NEXT 10 ROWS ONLY")
    }

    @Test("An Oracle search page keeps its search and filter inside the row limit")
    func oracleSearchPage() {
        let laterOn11 = SQLBuilder.buildSearchSelect(
            table: "EMP", schema: nil, type: .oracle, searchText: "", searchColumns: [],
            filters: Self.idFilter, columns: Self.empColumns, driver: Self.driver(Self.oracle11),
            limit: 10, offset: 20
        )
        #expect(laterOn11 == """
            SELECT "ID", "NAME" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" FROM \
            (SELECT "ID", "NAME" FROM "EMP" WHERE ("ID" = 5)) "tablepro_page" WHERE ROWNUM <= 30) \
            WHERE "tablepro_rn" > 20 ORDER BY "tablepro_rn"
            """)

        let firstOn23 = SQLBuilder.buildSearchSelect(
            table: "EMP", schema: nil, type: .oracle, searchText: "", searchColumns: [],
            filters: Self.idFilter, columns: Self.empColumns, driver: Self.driver(Self.oracle23),
            limit: 10, offset: 0
        )
        #expect(firstOn23 == "SELECT * FROM \"EMP\" WHERE (\"ID\" = 5) FETCH FIRST 10 ROWS ONLY")
    }

    @Test("A statement's leading rows on Oracle follow the release")
    func oracleLeadingRows() {
        let statement = "SELECT \"NOTE\" FROM \"EMP\" WHERE \"ID\" = 7"
        #expect(SQLBuilder.leadingRows(statement, limit: 1, type: .oracle, oracleRelease: Self.oracle23)
            == "SELECT \"NOTE\" FROM \"EMP\" WHERE \"ID\" = 7 FETCH FIRST 1 ROWS ONLY")
        #expect(SQLBuilder.leadingRows(statement, limit: 1, type: .oracle, oracleRelease: Self.oracle11)
            == "SELECT * FROM (SELECT \"NOTE\" FROM \"EMP\" WHERE \"ID\" = 7) WHERE ROWNUM <= 1")
    }

    @Test("The release is the one the session's driver reports, and no other engine's driver has one")
    func releaseComesFromTheDriver() {
        let driver = MockDatabaseDriver()
        #expect(SQLBuilder.oracleRelease(of: driver) == nil)
        driver.oracleServerRelease = Self.oracle11
        #expect(SQLBuilder.oracleRelease(of: driver) == Self.oracle11)
        #expect(SQLBuilder.oracleRelease(of: nil) == nil)
    }
}
