import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

@Suite(.timeLimit(.minutes(1)))
struct MySQLWholeFloatTests {
    private static let page = SQLBuilder.buildExportSelect(table: "t", schema: nil, type: .mysql, columns: [
        ColumnInfo(name: "f", typeName: "float"), ColumnInfo(name: "z", typeName: "float unsigned zerofill"),
        ColumnInfo(name: "price", typeName: "float(7,2)")
    ])
    private static let typed = "SELECT f, d FROM t"
    private static let namedAlike = "SELECT * FROM t"
    private static let aliased = "SELECT 1e0 AS tablepro_whole_float_total"

    // MySQL field types: 4 FLOAT and 5 DOUBLE, with 31 for undeclared decimals; 0x40 is ZEROFILL.
    private static let results = [
        page: FakeMySQLServer.TextResult(
            columns: [
                FakeMySQLServer.TextColumn(name: "f", type: 4, decimals: 31),
                FakeMySQLServer.TextColumn(name: "z", type: 4, flags: 0x40, decimals: 31),
                FakeMySQLServer.TextColumn(name: "price", type: 4, decimals: 2),
                FakeMySQLServer.TextColumn(name: "tablepro_whole_float_f", type: 5, length: 23, decimals: 31),
                FakeMySQLServer.TextColumn(name: "tablepro_whole_float_z", type: 5, length: 23, decimals: 31)
            ],
            rows: [
                ["3.14159", "000016777200", "1.50", "3.1415927410125732", "16777216"],
                [nil, "0000000000.1", "2.25", nil, "0.10000000149011612"],
                ["-0", "000000000000", "0.00", "0", "0"]
            ]
        ),
        typed: FakeMySQLServer.TextResult(
            columns: [
                FakeMySQLServer.TextColumn(name: "f", type: 4, decimals: 31),
                FakeMySQLServer.TextColumn(name: "d", type: 5, length: 23, decimals: 31)
            ],
            rows: [["3.14159", "3.1415927410125732"]]
        ),
        namedAlike: FakeMySQLServer.TextResult(
            columns: [
                FakeMySQLServer.TextColumn(name: "f", type: 4, decimals: 31, table: "t"),
                FakeMySQLServer.TextColumn(name: "tablepro_whole_float_f", type: 5, length: 23, decimals: 31, table: "t")
            ],
            rows: [["3.14159", "7"]]
        ),
        aliased: FakeMySQLServer.TextResult(
            columns: [FakeMySQLServer.TextColumn(name: "tablepro_whole_float_total", type: 5, length: 23, decimals: 31)],
            rows: [["1"]]
        )
    ]

    private static let whole: [[String?]] = [
        ["3.1415927", "000016777216", "1.50"],
        [nil, "0000000000.1", "2.25"],
        ["-0", "000000000000", "0.00"]
    ]

    private func withDriver<Value>(_ read: (MySQLDriver) async throws -> Value) async throws -> Value {
        let server = try FakeMySQLServer(identity: nil, results: Self.results)
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = MySQLDriver(
            host: "127.0.0.1", port: server.port, user: "app", password: "app-password", database: "",
            databaseType: .mysql
        )
        try await driver.connect()
        let value = try await read(driver)
        try await driver.disconnect()
        _ = await session
        return value
    }

    @Test("A page shows each FLOAT whole, without the columns that carried it")
    func pageIsWhole() async throws {
        let options = StreamOptions(lazyContext: LazyContext(table: "t", primaryKeyColumns: ["f"]))
        let read = try await withDriver { driver in
            var columns: [ColumnInfo] = []
            var rows: [Row] = []
            for try await element in driver.executeStreaming(query: Self.page, options: options) {
                switch element {
                case .columns(let header): columns = header
                case .row(let row): rows.append(row)
                default: break
                }
            }
            return (columns: columns, rows: rows)
        }
        #expect(read.columns.map(\.name) == ["f", "z", "price"])
        #expect(read.columns.map(\.typeName) == ["FLOAT", "FLOAT", "FLOAT"])
        #expect(read.rows.map(\.legacyValues) == Self.whole)
    }

    @Test("A FLOAT key names its own row when a cut value is read back")
    func floatKeyIsWhole() async throws {
        let options = StreamOptions(
            textTruncationBytes: 4, lazyContext: LazyContext(table: "t", primaryKeyColumns: ["f"])
        )
        let refs = try await withDriver { driver in
            var refs: [CellRef?] = []
            for try await element in driver.executeStreaming(query: Self.page, options: options) {
                if case .row(let row) = element { refs += row.cells.map(\.fullValueRef) }
            }
            return refs
        }
        #expect(refs.compactMap { $0 }.first?.primaryKey == [PrimaryKeyComponent(column: "f", value: "3.1415927")])
    }

    @Test("An export and a lookup read each FLOAT whole too")
    func exportAndLookupAreWhole() async throws {
        let read = try await withDriver { driver in
            var header: PluginStreamHeader?
            var rows: [PluginRow] = []
            for try await element in driver.exportRows(query: Self.page, readOnly: false) {
                switch element {
                case .header(let value): header = value
                case .rows(let batch): rows += batch
                }
            }
            return (names: header?.columns, rows: rows, lookup: try await driver.execute(query: Self.page))
        }
        #expect(read.names == ["f", "z", "price"])
        #expect(read.rows.map { $0.map(\.asText) } == Self.whole)
        #expect(read.lookup.columns.map(\.name) == ["f", "z", "price"])
        #expect(read.lookup.rows == Self.whole)
    }

    @Test("A typed query keeps its columns and the server's text")
    func typedQueryIsUntouched() async throws {
        let result = try await withDriver { try await $0.execute(query: Self.typed) }
        #expect(result.columns.map(\.name) == ["f", "d"])
        #expect(result.rows == [["3.14159", "3.1415927410125732"]])
    }

    @Test("A table's own column stays, whatever its name")
    func ownColumnStays() async throws {
        let result = try await withDriver { try await $0.execute(query: Self.namedAlike) }
        #expect(result.columns.map(\.name) == ["f", "tablepro_whole_float_f"])
        #expect(result.rows == [["3.14159", "7"]])
    }

    @Test("A typed query's own alias stays")
    func ownAliasStays() async throws {
        let result = try await withDriver { try await $0.execute(query: Self.aliased) }
        #expect(result.columns.map(\.name) == ["tablepro_whole_float_total"])
        #expect(result.rows == [["1"]])
    }
}
