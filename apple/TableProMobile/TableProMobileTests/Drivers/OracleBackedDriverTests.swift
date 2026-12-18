import Foundation
import os
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProOracleCore
import TableProPluginKit
import Testing

// A plugin read the test feeds. Only the grid holds its rows, so letting them go ends it, as the plugin's own read ends.
nonisolated private final class PluginRead: @unchecked Sendable {
    let feed: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    let released: AsyncStream<Void>
    private let lock = NSLock()
    private var rows: AsyncThrowingStream<PluginStreamElement, Error>?

    init() {
        let (rows, feed) = AsyncThrowingStream<PluginStreamElement, Error>.makeStream()
        let (released, signal) = AsyncStream<Void>.makeStream()
        feed.onTermination = { termination in
            if case .cancelled = termination {
                signal.yield()
                signal.finish()
            }
        }
        self.rows = rows
        self.feed = feed
        self.released = released
    }

    func open() -> AsyncThrowingStream<PluginStreamElement, Error> {
        lock.withLock {
            defer { rows = nil }
            return rows ?? AsyncThrowingStream { $0.finish() }
        }
    }
}

@Suite(.timeLimit(.minutes(1)))
struct OracleBackedDriverTests {
    private static let header = PluginStreamElement.header(PluginStreamHeader(
        columns: ["ID", "NOTE", "DATA"], columnTypeNames: ["NUMBER", "CLOB", "BLOB"]
    ))

    private static func makeDriver(_ connection: DatabaseConnection, password: String? = nil) throws -> OracleBackedDriver {
        try #require(try IOSDriverFactory().createDriver(for: connection, password: password) as? OracleBackedDriver)
    }

    private static func drain(_ stream: AsyncThrowingStream<StreamElement, Error>) async throws -> [StreamElement] {
        var elements: [StreamElement] = []
        for try await element in stream {
            elements.append(element)
        }
        return elements
    }

    private static func rows(of elements: [StreamElement]) -> [Row] {
        elements.compactMap { element -> Row? in
            if case .row(let row) = element { return row }
            return nil
        }
    }

    @Test("The factory hands the connection's sign-in, identifier, role, encryption and connect timeout to the plugin")
    func factoryHandsTheConnectionOver() throws {
        let connection = DatabaseConnection(
            type: .oracle,
            host: "db.example.com",
            port: 1_522,
            username: "hr",
            database: "ORCL",
            additionalFields: [
                OracleConnectionOptions.AdditionalFieldKey.connectionType: OracleConnectionOptions.IdentifierMode.sid.rawValue,
                OracleConnectionOptions.AdditionalFieldKey.sid: "XE",
                OracleConnectionOptions.AdditionalFieldKey.role: OracleConnectionOptions.Role.sysdba.rawValue,
                OracleConnectionOptions.AdditionalFieldKey.networkEncryption:
                    OracleConnectionOptions.NetworkEncryption.required.rawValue,
                DatabaseConnection.connectTimeoutSecondsKey: "12",
            ]
        )

        let driver = try Self.makeDriver(connection, password: "secret")
        let config = try #require(driver.plugin as? OraclePluginDriver).config

        #expect(config.host == "db.example.com")
        #expect(config.port == 1_522)
        #expect(config.username == "hr")
        #expect(config.password == "secret")
        #expect(OracleConnectionOptions.identifierMode(from: config.additionalFields) == .sid)
        #expect(config.additionalFields[OracleConnectionOptions.AdditionalFieldKey.sid] == "XE")
        #expect(OracleConnectionOptions.role(from: config.additionalFields) == .sysdba)
        #expect(OracleConnectionOptions.networkEncryption(from: config.additionalFields) == .required)
        #expect(OracleConnectionOptions.loginTimeoutSeconds(from: config.additionalFields) == 12)
        #expect(driver.dialedHosts == ["db.example.com"])
    }

    @Test("A connection with no fields signs in by service name with a normal role")
    func defaultsToServiceName() throws {
        let driver = try Self.makeDriver(DatabaseConnection(type: .oracle, host: "db.example.com", port: 1_521))
        let config = try #require(driver.plugin as? OraclePluginDriver).config

        #expect(OracleConnectionOptions.identifierMode(from: config.additionalFields) == .service)
        #expect(OracleConnectionOptions.role(from: config.additionalFields) == .normal)
    }

    // The driver lists columns through the plugin's catalog and `ColumnInfo(from:)`.
    @Test("Identity and virtual columns read as auto-increment and generated, which the new row form leaves to the server")
    func identityAndVirtualColumnsAreFlagged() async throws {
        let release = OracleServerRelease(major: 23)
        let reads = RecordedCatalogReads([
            OracleSchemaQueries.columns(schema: "APP", table: "ORDERS", release: release): [
                ["ID", "NUMBER", "22", "10", "0", "N", "Y", nil, "NO", "YES", "NO", "NO", "ALWAYS"],
                ["TOTAL", "NUMBER", "22", nil, nil, "Y", "N", "\"PRICE\"*2", "YES", "NO", "NO", "NO", nil],
                ["NOTE", "VARCHAR2", "40", nil, nil, "Y", "N", nil, "NO", "NO", "NO", "NO", nil, "40", "B"],
            ],
        ])
        let catalog = OracleExportCatalog(
            run: { statement in
                OracleRawResult(
                    columns: [],
                    rows: try reads.rows(statement).map { row in
                        row.map { cell -> OracleRawCell in
                            switch cell {
                            case .null: .null
                            case .text(let text): .string(text)
                            case .bytes(let data): .bytes(data)
                            }
                        }
                    },
                    affectedRows: 0,
                    isTruncated: false
                )
            },
            currentSchema: "APP",
            fallbackSchema: "APP",
            release: release,
            principalState: OSAllocatedUnfairLock(initialState: OraclePrincipalState()),
            coreError: { $0 as? OracleCoreError }
        )

        let columns = try await catalog.fetchColumns(table: "ORDERS", schema: "APP").enumerated().map { index, column in
            ColumnInfo(from: column, ordinalPosition: index)
        }

        let autoIncrementing = columns.map { $0.isAutoIncrement }
        let generated = columns.map { $0.isGenerated }
        let rejectingWrites = columns.map { $0.rejectsWrittenValues }
        let serverOwned = columns.map { $0.isServerOwned }
        #expect(autoIncrementing == [true, false, false])
        #expect(generated == [false, true, false])
        #expect(rejectingWrites == [true, false, false])
        #expect(serverOwned == [true, true, false])
    }

    @Test("Rows are edited through SQLBuilder, never the plugin's own writer")
    func editsStayOnSQLBuilder() throws {
        let driver: any DatabaseDriver = try Self.makeDriver(DatabaseConnection(type: .oracle, host: "db.example.com"))

        #expect(!(driver is any DriverRowWriting))
        #expect(RowLocator.identity(of: driver) == .keyColumns)
    }

    @Test("Stop on a session that never connected does nothing")
    func stopBeforeConnecting() async throws {
        try await Self.makeDriver(DatabaseConnection(type: .oracle, host: "db.example.com")).cancelCurrentQuery()
    }

    // Only a login sets the release, so the driver tests below run at the release a never-connected session has:
    // unknown, which takes the forms 11g reads.
    @Test("A session that never connected reports no release to SQLBuilder")
    func neverConnectedReportsNoRelease() throws {
        let driver = try Self.makeDriver(DatabaseConnection(type: .oracle, host: "db.example.com"))

        #expect(driver.oracleServerRelease == nil)
        #expect(SQLBuilder.oracleRelease(of: driver) == nil)
    }

    @Test("The plugin's browse and filtered pages read through ROWNUM while the release is unknown, and are never nil")
    func pluginPagesWithoutARelease() throws {
        let plugin = try Self.makeDriver(DatabaseConnection(type: .oracle, host: "db.example.com")).plugin

        let first = plugin.buildBrowseQuery(
            table: "EMP", schema: "HR", sortColumns: [], columns: ["ID", "NAME"], limit: 100, offset: 0
        )
        #expect(first == "SELECT * FROM (SELECT * FROM \"HR\".\"EMP\") WHERE ROWNUM <= 100")

        let later = plugin.buildBrowseQuery(
            table: "EMP", schema: "HR", sortColumns: [(columnIndex: 0, ascending: true)], columns: ["ID", "NAME"],
            limit: 100, offset: 200
        )
        #expect(later == """
            SELECT "ID", "NAME" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" FROM \
            (SELECT "ID", "NAME" FROM "HR"."EMP" ORDER BY "ID" ASC) "tablepro_page" WHERE ROWNUM <= 300) \
            WHERE "tablepro_rn" > 200 ORDER BY "tablepro_rn"
            """)

        let filtered = try #require(plugin.buildFilteredQuery(
            table: "EMP", schema: "HR", filters: [(column: "ID", op: "=", value: "5")], logicMode: "and",
            sortColumns: [], columns: ["ID", "NAME"], limit: 100, offset: 0
        ))
        #expect(filtered.hasPrefix("SELECT * FROM (SELECT * FROM \"HR\".\"EMP\" WHERE "))
        #expect(filtered.hasSuffix(") WHERE ROWNUM <= 100"))
        #expect(!filtered.contains("FETCH"))
    }

    @Test("The plugin windows a host statement while the release is unknown, and gives no window for a later page without columns")
    func pluginWindowsWithoutARelease() throws {
        let plugin = try Self.makeDriver(DatabaseConnection(type: .oracle, host: "db.example.com")).plugin
        let statement = "SELECT * FROM \"HR\".\"EMP\" ORDER BY \"ID\""

        #expect(plugin.windowedStatement(statement, columns: ["ID"], limit: 50, offset: 0)
            == "SELECT * FROM (SELECT * FROM \"HR\".\"EMP\" ORDER BY \"ID\") WHERE ROWNUM <= 50")
        #expect(plugin.windowedStatement(statement, columns: ["ID"], limit: 50, offset: 50) == """
            SELECT "ID" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" FROM \
            (SELECT * FROM "HR"."EMP" ORDER BY "ID") "tablepro_page" WHERE ROWNUM <= 100) \
            WHERE "tablepro_rn" > 50 ORDER BY "tablepro_rn"
            """)
        #expect(plugin.windowedStatement(statement, columns: [], limit: 50, offset: 50) == nil)
    }

    @Test("The plugin's browse SQL takes the row limiting clause from 12c and ROWNUM before it")
    func browseSQLFollowsTheRelease() {
        func page(offset: Int, release: OracleServerRelease?) -> String {
            OracleBrowseSQL.browseQuery(
                qualifiedTable: "\"HR\".\"EMP\"", sortColumns: [(columnIndex: 0, ascending: true)],
                columns: ["ID", "NAME"], limit: 10, offset: offset, release: release
            )
        }

        #expect(page(offset: 0, release: OracleServerRelease(major: 23, update: 26))
            == "SELECT * FROM \"HR\".\"EMP\" ORDER BY \"ID\" ASC FETCH FIRST 10 ROWS ONLY")
        #expect(page(offset: 20, release: OracleServerRelease(major: 12, update: 1))
            == "SELECT * FROM \"HR\".\"EMP\" ORDER BY \"ID\" ASC OFFSET 20 ROWS FETCH NEXT 10 ROWS ONLY")
        #expect(page(offset: 0, release: OracleServerRelease(major: 11, update: 2))
            == "SELECT * FROM (SELECT * FROM \"HR\".\"EMP\" ORDER BY \"ID\" ASC) WHERE ROWNUM <= 10")
        #expect(page(offset: 20, release: OracleServerRelease(major: 11, update: 2)) == """
            SELECT "ID", "NAME" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" FROM \
            (SELECT "ID", "NAME" FROM "HR"."EMP" ORDER BY "ID" ASC) "tablepro_page" WHERE ROWNUM <= 30) \
            WHERE "tablepro_rn" > 20 ORDER BY "tablepro_rn"
            """)
    }

    @Test("A long value is cut for display with a reference built from the key, and bytes stay a binary cell")
    func gridCutsEachRow() async throws {
        let read = PluginRead()
        read.feed.yield(Self.header)
        read.feed.yield(.rows([[.text("7"), .text(String(repeating: "x", count: 5_000)), .bytes(Data([0x01, 0x02]))]]))
        read.feed.finish()
        let options = StreamOptions(maxRows: 10, lazyContext: LazyContext(table: "NOTES", primaryKeyColumns: ["ID"]))

        let elements = try await Self.drain(OracleBackedDriver.gridRows(options: options) { read.open() })

        let row = try #require(Self.rows(of: elements).first)
        guard case .text(let id) = row.cells[0] else {
            Issue.record("the key should stay whole")
            return
        }
        #expect(id == "7")
        guard case .truncatedText(_, let totalBytes, let ref) = row.cells[1] else {
            Issue.record("the long value should be cut for display")
            return
        }
        #expect(totalBytes == 5_000)
        #expect(ref?.primaryKey == [PrimaryKeyComponent(column: "ID", value: "7")])
        guard case .binary(let count, _) = row.cells[2] else {
            Issue.record("bytes should arrive as a binary cell")
            return
        }
        #expect(count == 2)
    }

    @Test("A read stops at the cap, says so, and lets the plugin's read go")
    func gridStopsAtTheCap() async throws {
        let read = PluginRead()
        read.feed.yield(Self.header)
        for id in 1...3 {
            read.feed.yield(.rows([[.text(String(id)), .text("n"), .null]]))
        }

        let elements = try await Self.drain(OracleBackedDriver.gridRows(options: StreamOptions(maxRows: 2)) { read.open() })

        #expect(Self.rows(of: elements).count == 2)
        let reason = elements.compactMap { element -> TruncationReason? in
            if case .truncated(let reason) = element { return reason }
            return nil
        }.first
        guard case .rowCap(2) = reason else {
            Issue.record("the read should end at its row cap")
            return
        }
        for await _ in read.released { break }
    }

    @Test("Stop lets the plugin's read go")
    func stopReleasesTheRead() async throws {
        let read = PluginRead()
        read.feed.yield(Self.header)
        read.feed.yield(.rows([[.text("1"), .text("n"), .null]]))
        let (firstRow, sawRow) = AsyncStream<Void>.makeStream()
        let grid = OracleBackedDriver.gridRows(options: StreamOptions(maxRows: 10)) { read.open() }

        let reader = Task {
            for try await element in grid {
                if case .row = element { sawRow.yield() }
            }
        }
        for await _ in firstRow { break }
        reader.cancel()

        for await _ in read.released { break }
    }

    @Test("A failed read reports the plugin's error")
    func gridPassesTheErrorOn() async throws {
        let read = PluginRead()
        read.feed.yield(Self.header)
        read.feed.finish(throwing: OraclePluginError(core: .queryFailed("ORA-00942: table or view does not exist")))

        let error = await #expect(throws: OraclePluginError.self) {
            _ = try await Self.drain(OracleBackedDriver.gridRows(options: StreamOptions(maxRows: 10)) { read.open() })
        }

        #expect(error?.localizedDescription.contains("ORA-00942") == true)
    }
}
