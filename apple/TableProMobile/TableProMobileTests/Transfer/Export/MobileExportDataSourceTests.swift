import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

struct MobileExportDataSourceTests {
    private func table(_ name: String, schema: String? = "public", scope: PluginExportRowScope = .unrestricted) -> PluginExportTable {
        PluginExportTable(
            name: name, databaseName: "", tableType: "table", schema: schema, kind: .table, rowScope: scope
        )
    }

    private func collect(_ stream: AsyncThrowingStream<PluginStreamElement, Error>) async throws
        -> (header: PluginStreamHeader?, rows: [PluginRow]) {
        var header: PluginStreamHeader?
        var rows: [PluginRow] = []
        for try await element in stream {
            switch element {
            case .header(let value): header = value
            case .rows(let batch): rows += batch
            }
        }
        return (header, rows)
    }

    @Test("Rows reach the format as the driver read them: bytes, NULL and the column types kept")
    func bytesNullAndTypesPassThrough() async throws {
        let driver = RecordingTransferDriver()
        let blob = Data([0x00, 0xFF, 0x10])
        driver.scriptedRows["SELECT * FROM \"public\".\"files\""] = (
            PluginStreamHeader(columns: ["id", "body", "note"], columnTypeNames: ["int4", "bytea", "text"]),
            [[.text("1"), .bytes(blob), .null]]
        )
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: driver, databaseType: .postgresql, readOnly: false
        )

        let read = try await collect(source.streamRows(for: table("files")))

        #expect(read.header?.columnTypeNames == ["int4", "bytea", "text"])
        #expect(read.rows == [[.text("1"), .bytes(blob), .null]])
    }

    @Test("SQL Server tables of one name in two schemas are counted and named apart")
    func unreadableTextIsNamedBySchema() async throws {
        let driver = RecordingTransferDriver()
        let header = PluginStreamHeader(columns: ["id", "note"], columnTypeNames: ["int", "varchar"])
        driver.scriptedRows["SELECT * FROM \"sales\".\"orders\""] = (header, [[.text("1"), .text("a\u{FFFD}b")]])
        driver.scriptedRows["SELECT * FROM \"archive\".\"orders\""] = (
            header, [[.text("1"), .text("\u{FFFD}")], [.text("2"), .text("\u{FFFD}")]]
        )
        let unreadableText = UnreadableTextTally(databaseType: .mssql)
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: driver, databaseType: .mssql, readOnly: false,
            unreadableText: unreadableText
        )

        _ = try await collect(source.streamRows(for: table("orders", schema: "sales")))
        _ = try await collect(source.streamRows(for: table("orders", schema: "archive")))

        #expect(unreadableText.warnings() == [
            UnreadableTextTally.warning(count: 1, table: "sales.orders"),
            UnreadableTextTally.warning(count: 2, table: "archive.orders")
        ])
    }

    @Test("SQL Server tables whose schema and name join to the same dotted text are counted and named apart")
    func unreadableTextQuotesDottedParts() async throws {
        let driver = RecordingTransferDriver()
        let header = PluginStreamHeader(columns: ["id", "note"], columnTypeNames: ["int", "varchar"])
        driver.scriptedRows["SELECT * FROM \"a.b\".\"c\""] = (header, [[.text("1"), .text("\u{FFFD}")]])
        driver.scriptedRows["SELECT * FROM \"a\".\"b.c\""] = (
            header, [[.text("1"), .text("\u{FFFD}")], [.text("2"), .text("\u{FFFD}")]]
        )
        let unreadableText = UnreadableTextTally(databaseType: .mssql)
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: driver, databaseType: .mssql, readOnly: false,
            unreadableText: unreadableText
        )

        _ = try await collect(source.streamRows(for: table("c", schema: "a.b")))
        _ = try await collect(source.streamRows(for: table("b.c", schema: "a")))

        #expect(unreadableText.warnings() == [
            UnreadableTextTally.warning(count: 1, table: "\"a.b\".c"),
            UnreadableTextTally.warning(count: 2, table: "a.\"b.c\"")
        ])
    }

    @Test("Read-Only reads every row through the driver's read-only mode")
    func readOnlyReachesTheDriver() async throws {
        let driver = RecordingTransferDriver()
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: driver, databaseType: .postgresql, readOnly: true
        )
        _ = try await collect(source.streamRows(for: table("t")))
        #expect(driver.exportReadOnlyFlags == [true])
    }

    @Test("A row scope narrows the columns and rows the way the macOS adapter does")
    func rowScopeNarrowsTheSelect() throws {
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: RecordingTransferDriver(), databaseType: .postgresql, readOnly: false
        )
        let scoped = table("t", scope: PluginExportRowScope(filter: "id > 3;", rowLimit: 10, columns: ["id", "name"]))

        #expect(try source.rowsQuery(for: scoped)
            == "SELECT \"id\", \"name\" FROM \"public\".\"t\" WHERE id > 3 LIMIT 10 OFFSET 0")
        #expect(source.rowCountQuery(for: scoped) == nil)
        #expect(source.rowCountQuery(for: table("t")) == "SELECT COUNT(*) FROM \"public\".\"t\"")
    }

    // 11g has no row limiting clause, so the 12c form there fails the whole export with ORA-00933.
    @Test("An Oracle row limit follows the release the export's driver reports")
    func oracleRowLimitFollowsTheRelease() throws {
        let driver = MockDatabaseDriver()
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(databaseTypeId: "Oracle"), driver: driver, databaseType: .oracle, readOnly: false
        )
        let scoped = table("EMP", schema: "HR", scope: PluginExportRowScope(filter: "ID > 3", rowLimit: 10, columns: ["ID", "NAME"]))

        driver.oracleServerRelease = OracleServerRelease(major: 23, update: 26)
        #expect(try source.rowsQuery(for: scoped)
            == "SELECT \"ID\", \"NAME\" FROM \"HR\".\"EMP\" WHERE ID > 3 FETCH FIRST 10 ROWS ONLY")

        for release in [OracleServerRelease(major: 11, update: 2), nil] {
            driver.oracleServerRelease = release
            #expect(try source.rowsQuery(for: scoped)
                == "SELECT * FROM (SELECT \"ID\", \"NAME\" FROM \"HR\".\"EMP\" WHERE ID > 3) WHERE ROWNUM <= 10")
        }
    }

    @Test("The engine's own rows statement wins when the scope is the whole object")
    func catalogRowsQueryWins() throws {
        let catalog = StubExportCatalog()
        catalog.customRowsQuery = "SELECT * FROM ONLY \"public\".\"t\""
        let source = MobileExportDataSource(
            catalog: catalog, driver: RecordingTransferDriver(), databaseType: .postgresql, readOnly: false
        )
        #expect(try source.rowsQuery(for: table("t")) == "SELECT * FROM ONLY \"public\".\"t\"")
        #expect(source.rowCountQuery(for: table("t")) == nil)
    }

    @Test("A parent read without its descendants takes the catalog's source and condition, the engine's statement aside")
    func descendantsLeftOutThroughTheCatalogSource() async throws {
        let catalog = StubExportCatalog()
        catalog.customRowsQuery = "SELECT * FROM custom"
        catalog.excludesDescendants = true
        let driver = RecordingTransferDriver()
        let source = MobileExportDataSource(catalog: catalog, driver: driver, databaseType: .postgresql, readOnly: false)
        let scoped = table("t", scope: PluginExportRowScope(filter: "id > 3", rowLimit: 5, columns: ["id"]))

        #expect(try source.rowsQuery(for: scoped, from: PluginRowSource(from: "s.t", condition: "tableoid <> 1"))
            == "SELECT \"id\" FROM s.t WHERE (tableoid <> 1) AND (id > 3) LIMIT 5 OFFSET 0")

        _ = try await collect(source.streamRows(for: table("t"), excludingDescendants: nil))
        _ = try await collect(source.streamRows(for: table("t"), excludingDescendants: [table("leaf")]))
        #expect(driver.executed == [
            "SELECT * FROM ONLY \"public\".\"t\"",
            "SELECT * FROM \"public\".\"t\" WHERE tableoid NOT IN (\"public\".\"leaf\")"
        ])
    }

    @Test("Without a source from the catalog a parent is read as every other table is")
    func noSourceReadsTheTable() async throws {
        let driver = RecordingTransferDriver()
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: driver, databaseType: .postgresql, readOnly: false
        )
        _ = try await collect(source.streamRows(for: table("t"), excludingDescendants: nil))
        #expect(driver.executed == ["SELECT * FROM \"public\".\"t\""])
    }

    private func driverWithInvisibleKey() -> RecordingTransferDriver {
        let driver = RecordingTransferDriver()
        driver.shownColumns = ["t": [
            ColumnInfo(name: "my_row_id", typeName: "bigint", isPrimaryKey: true, ordinalPosition: 0, isInvisible: true),
            ColumnInfo(name: "name", typeName: "text", ordinalPosition: 1)
        ]]
        return driver
    }

    @Test("A MySQL export names every column of a table with an invisible one, whole or narrowed")
    func invisibleColumnsAreExported() async throws {
        let driver = driverWithInvisibleKey()
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(databaseTypeId: "MySQL"), driver: driver, databaseType: .mysql, readOnly: false
        )
        _ = try await collect(source.streamRows(for: table("t", schema: "shop")))
        _ = try await collect(source.streamRows(for: table("t", schema: "shop", scope: PluginExportRowScope(rowLimit: 5))))
        _ = try await collect(source.streamRows(for: table("visible", schema: "shop")))
        #expect(driver.executed == [
            "SELECT \"my_row_id\", \"name\" FROM \"shop\".\"t\"",
            "SELECT \"my_row_id\", \"name\" FROM \"shop\".\"t\" LIMIT 5 OFFSET 0",
            "SELECT * FROM \"shop\".\"visible\""
        ])
    }

    @Test("A table the catalog says has an invisible column is read as the session sees it, a temporary one included")
    func bulkReadDoesNotNameTheColumns() async throws {
        var hidden = PluginColumnInfo(name: "note", dataType: "TEXT")
        hidden.isInvisible = true
        let catalog = StubExportCatalog(databaseTypeId: "MySQL")
        catalog.columns = ["t": [PluginColumnInfo(name: "id", dataType: "INT"), hidden]]
        let driver = RecordingTransferDriver()
        driver.shownColumns = ["t": [
            ColumnInfo(name: "id", typeName: "int", ordinalPosition: 0),
            ColumnInfo(name: "payload", typeName: "text", ordinalPosition: 1)
        ]]
        let source = MobileExportDataSource(catalog: catalog, driver: driver, databaseType: .mariadb, readOnly: false)
        _ = try await source.fetchAllColumns(databaseName: "")
        _ = try await collect(source.streamRows(for: table("t", schema: "shop")))
        #expect(driver.executed == ["SELECT * FROM \"shop\".\"t\""])
    }

    @Test("A MySQL, MariaDB or TiDB export selects the FLOAT columns it writes whole",
          arguments: [DatabaseType.mysql, .mariadb, .tidb])
    func floatsAreExportedWhole(type: DatabaseType) async throws {
        let catalog = StubExportCatalog(databaseTypeId: type.rawValue)
        catalog.columns = ["t": [PluginColumnInfo(name: "id", dataType: "INT"), PluginColumnInfo(name: "f", dataType: "FLOAT")]]
        let driver = RecordingTransferDriver()
        driver.shownColumns = ["t": [
            ColumnInfo(name: "id", typeName: "int", ordinalPosition: 0),
            ColumnInfo(name: "f", typeName: "float", ordinalPosition: 1)
        ]]
        let source = MobileExportDataSource(catalog: catalog, driver: driver, databaseType: type, readOnly: false)
        _ = try await source.fetchAllColumns(databaseName: "")
        _ = try await collect(source.streamRows(for: table("t", schema: "shop")))
        for columns in [["id", "f"], ["id"]] {
            _ = try await collect(source.streamRows(for: table("t", schema: "shop", scope: PluginExportRowScope(columns: columns))))
        }
        #expect(driver.executed == [
            "SELECT *, `f` + 0e0 AS `tablepro_whole_float_f` FROM \"shop\".\"t\"",
            "SELECT \"id\", \"f\", `f` + 0e0 AS `tablepro_whole_float_f` FROM \"shop\".\"t\"",
            "SELECT \"id\" FROM \"shop\".\"t\""
        ])
    }

    @Test("An export on any other engine keeps `*`")
    func otherEnginesKeepTheStar() async throws {
        let driver = driverWithInvisibleKey()
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: driver, databaseType: .postgresql, readOnly: false
        )
        _ = try await collect(source.streamRows(for: table("t")))
        #expect(driver.executed == ["SELECT * FROM \"public\".\"t\""])
    }

    @Test("An engine with no schema layer qualifies by the database the catalog named")
    func databaseQualifiesWithoutSchema() {
        let source = MobileExportDataSource(
            catalog: StubExportCatalog(databaseTypeId: "MySQL"), driver: RecordingTransferDriver(),
            databaseType: .mysql, readOnly: false
        )
        let object = PluginExportTable(name: "t", databaseName: "shop", tableType: "table", schema: nil, kind: .table)
        #expect(source.qualifiedName(of: object) == "\"shop\".\"t\"")
    }

    // On the session holding the user's transaction, the dump's COMMIT would end the user's work.
    @Test("Snapshot statements are dropped on the user's session and at Read-Only, and sent otherwise")
    func snapshotStatementsSkipWhereTheyCannotRun() async throws {
        let onSession = RecordingTransferDriver()
        let sessionSource = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: onSession, databaseType: .sqlite, readOnly: false,
            skipsSnapshotStatements: true
        )
        _ = try await sessionSource.execute(query: "BEGIN")
        _ = try await sessionSource.execute(query: "  COMMIT")
        #expect(onSession.executed.isEmpty)

        let readOnly = RecordingTransferDriver()
        let readOnlySource = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: readOnly, databaseType: .postgresql, readOnly: true
        )
        _ = try await readOnlySource.execute(query: "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        #expect(readOnly.executed.isEmpty)

        let dedicated = RecordingTransferDriver()
        let dedicatedSource = MobileExportDataSource(
            catalog: StubExportCatalog(), driver: dedicated, databaseType: .postgresql, readOnly: false
        )
        _ = try await dedicatedSource.execute(query: "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        #expect(dedicated.executed == ["BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY"])
    }

    @Test("A routine whose kind is unknown gets no drop, since PostgreSQL refuses the wrong one")
    func routineWithoutKindWritesNoDrop() {
        let catalog = StubExportCatalog()
        catalog.dropStatements = ["f": "DROP FUNCTION IF EXISTS f"]
        let source = MobileExportDataSource(
            catalog: catalog, driver: RecordingTransferDriver(), databaseType: .postgresql, readOnly: false
        )
        let known = PluginExportTable(name: "f", databaseName: "", tableType: "function", schema: nil, kind: .routine)
        let unknown = PluginExportTable(name: "f", databaseName: "", tableType: "routine", schema: nil, kind: .routine)
        #expect(source.dropStatement(for: known) == "DROP FUNCTION IF EXISTS f")
        #expect(source.dropStatement(for: unknown) == nil)
    }

    @Test("Selected rows refuse a cut or binary cell and keep every other value")
    func rowSetRefusesIncompleteCells() throws {
        let columns = [
            ColumnInfo(name: "id", typeName: "int", ordinalPosition: 0),
            ColumnInfo(name: "photo", typeName: "blob", ordinalPosition: 1)
        ]
        #expect(throws: ClipboardExporter.IncompleteValues(columns: ["photo"])) {
            try ExportRowSet(columns: columns, cells: [[.text("1"), .binary(byteCount: 4, ref: nil)]])
        }
        let rows = try ExportRowSet(columns: columns, cells: [[.text("1"), .null]])
        #expect(rows.rows == [[.text("1"), .null]])
        #expect(rows.columnTypeNames == ["int", "blob"])
    }

    @Test("Held rows take the SQL format's snapshot statements as no-ops and refuse any other statement")
    func rowsSourcePassesSnapshotStatements() async throws {
        let source = MobileRowsExportDataSource(
            rows: ExportRowSet(columns: ["n"], columnTypeNames: ["int"], rows: [[.text("1")]]),
            databaseType: .postgresql, sessionDriver: nil
        )
        for dialect in [SqlDialect.mysql, .postgres, .sqlite] {
            let snapshot = SQLExportSnapshot(dialect: dialect)
            try await snapshot.begin(on: source)
            await snapshot.end(on: source)
        }
        _ = try await source.execute(query: "COMMIT")
        _ = try await source.execute(query: "ROLLBACK")
        await #expect(throws: PluginExportError.self) {
            _ = try await source.execute(query: "SELECT 1")
        }
    }

    @Test("Held rows stream a slice at a time after the header")
    func rowsSourceStreamsInSlices() async throws {
        let values = (0..<1_200).map { [PluginCellValue.text("\($0)")] }
        let source = MobileRowsExportDataSource(
            rows: ExportRowSet(columns: ["n"], columnTypeNames: ["int"], rows: values),
            databaseType: .postgresql, sessionDriver: nil
        )
        var batches: [Int] = []
        for try await element in source.streamRows(table: "q", databaseName: "") {
            if case .rows(let rows) = element { batches.append(rows.count) }
        }
        #expect(batches == [500, 500, 200])
        #expect(try await source.fetchApproximateRowCount(table: "q", databaseName: "") == 1_200)
    }

    @Test("Held rows of a table name its generated columns, which an INSERT leaves out")
    func rowsSourceNamesGeneratedColumns() async throws {
        let columns = ["a", "g"].map { ColumnInfo(name: $0, typeName: "int", ordinalPosition: 0) }
        let source = MobileRowsExportDataSource(
            rows: try ExportRowSet(
                columns: columns, cells: [[.text("1"), .text("2")]], generatedColumns: [CatalogName("g")]
            ),
            databaseType: .mysql, sessionDriver: nil
        )
        let generated = try await source.fetchColumns(table: "t", databaseName: "")
        #expect(generated.map(\.name) == ["g"])
        #expect(generated.allSatisfy { $0.isGenerated })
    }

    private static func result(readsValueTypes: Bool, adding added: [String] = []) -> PluginExportTable {
        var table = PluginExportTable(
            name: "q", databaseName: "", tableType: "query", optionValues: [], schema: nil, kind: .table
        )
        table.readsValueTypes = readsValueTypes
        table.addedSelectItems = added
        return table
    }

    @Test("Held rows end with their values' types for a format that reads them, and only for one")
    func rowsSourceAddsValueTypes() async throws {
        let columns = ["id", "v"].map { ColumnInfo(name: $0, typeName: $0 == "v" ? "sql_variant" : "int", ordinalPosition: 0) }
        let source = MobileRowsExportDataSource(
            rows: try ExportRowSet(
                columns: columns, cells: [[.text("1"), .text("7")], [.text("2"), .text("a")]], valueTypes: [[1: "int"], [:]]
            ),
            databaseType: .mssql, sessionDriver: nil
        )
        var headers: [PluginStreamHeader] = []
        var rows: [PluginRow] = []
        for readsValueTypes in [true, false] {
            for try await element in source.streamRows(for: Self.result(readsValueTypes: readsValueTypes)) {
                switch element {
                case .header(let header): headers.append(header)
                case .rows(let batch): rows += batch
                }
            }
        }
        #expect(headers.map(\.valueTypeColumns) == [[1: 2], nil])
        #expect(headers.map(\.columnTypeNames) == [["int", "sql_variant", "sql_variant"], ["int", "sql_variant"]])
        #expect(rows == [["1", "7", "int"], ["2", "a", .null], ["1", "7"], ["2", "a"]])
    }

    @Test("A read of a table takes the select items a format adds, and any other read asks the driver for the types")
    func querySourceAsksForValueTypes() async throws {
        let driver = RecordingTransferDriver()
        func read(_ select: ExportSelect, _ table: PluginExportTable) async throws {
            let source = MobileQueryExportDataSource(select: select, driver: driver, databaseType: .mssql, readOnly: true)
            for try await _ in source.streamRows(for: table) {}
        }
        let browsed = DataBrowserViewModel.rowsSelect(
            table: "t", schema: "dbo", database: nil, type: .mssql, keys: [], columns: []
        )
        try await read(browsed, Self.result(readsValueTypes: true, adding: ["x AS [tablepro_1]"]))
        try await read(ExportSelect(sql: "SELECT v FROM t"), Self.result(readsValueTypes: true))
        try await read(ExportSelect(sql: "SELECT 1"), Self.result(readsValueTypes: false))

        #expect(driver.executed == [
            "SELECT *, x AS [tablepro_1] FROM [dbo].[t] WHERE 1 = 0", "SELECT v FROM t", "SELECT 1"
        ])
        #expect(driver.typedExportReads == ["SELECT v FROM t"])
    }
}
