import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

struct ClickHouseOnIOSTests {
    private func driver() -> PluginRowWritingDriver {
        let config = DriverConnectionConfig(host: "ch.example.com", port: 8_123, username: "u", password: "p", database: "default")
        return PluginRowWritingDriver(
            plugin: ClickHousePluginDriver(config: config),
            dialedHosts: [],
            rowIdentity: .everyColumn,
            readsOnly: { _ in true }
        )
    }

    // The sorting key ClickHouse reports as its primary key is not unique: a key-only predicate deletes every row with
    // that key, and a plain UPDATE fails before 25.7 (measured on 25.8 without block numbers: NOT_IMPLEMENTED).
    @Test("A row edit matches every column the row was read with, pinned to the part its lookup finds")
    func editMatchesTheWholeRow() throws {
        let writes = try driver().updateWrites(
            table: "events",
            schema: nil,
            columns: ["id", "name", "note"],
            originalRow: ["1", "signup", nil],
            documentLocator: nil,
            changes: [(column: "name", value: "purchase")]
        )

        let write = try #require(writes.first)
        #expect(write.statement
            == "UPDATE `events` SET `name` = ? WHERE `id` = ? AND `name` = ? AND `note` IS NULL AND _part IN (?)")
        #expect(write.parameters == ["purchase", "1", "signup"])
        #expect(write.lookup?.query == "SELECT _part FROM `events` WHERE `id` = ? AND `name` = ? AND `note` IS NULL LIMIT 2")
    }

    @Test("A row delete matches every column the row was read with, pinned to the part its lookup finds")
    func deleteMatchesTheWholeRow() throws {
        let writes = try driver().deleteWrites(
            table: "events", schema: nil, columns: ["id", "name"], originalRow: ["1", "signup"], documentLocator: nil
        )

        #expect(writes.map(\.statement) == ["DELETE FROM `events` WHERE `id` = ? AND `name` = ? AND _part IN (?)"])
    }

    @Test("A new row names only the columns it sets")
    func insertNamesOnlySetColumns() throws {
        let writes = try driver().insertWrites(
            table: "events", schema: nil, columns: ["id", "name", "note"], values: [(column: "name", value: "x")]
        )

        #expect(writes.map(\.statement) == ["INSERT INTO `events` (`name`) VALUES (?)"])
    }

    @Test("String literals escape backslashes the way ClickHouse reads them")
    func literalsEscapeBackslashes() {
        #expect(driver().escapeStringLiteral(#"a\'b"#) == #"a\\''b"#)
    }

    @Test("Names are quoted with backquotes, a backslash or backquote inside escaped")
    func namesAreBackquoted() {
        #expect(SQLBuilder.quoteIdentifier("a`b\\c", for: .clickhouse) == #"`a\`b\\c`"#)
        #expect(SQLBuilder.buildSelect(table: "events", schema: nil, type: .clickhouse, limit: 10, offset: 20)
            == "SELECT * FROM `events` LIMIT 10 OFFSET 20")
    }

    @Test("The factory opens ClickHouse through the plugin driver, matching rows on every column")
    func factoryOpensClickHouse() throws {
        let connection = DatabaseConnection(type: .clickhouse, host: "ch.example.com", port: 8_123, database: "default")

        let opened = try IOSDriverFactory(materializer: CertificateMaterializer(store: InMemoryCertificateStore()))
            .createDriver(for: connection, password: "p")

        let writer = try #require(opened as? PluginRowWritingDriver)
        #expect(writer.rowIdentity == .everyColumn)
        #expect(writer.supportsTransactions == false)
    }

    @Test("Each iOS SSL mode reaches the plugin as the Mac mode of the same name, with its files")
    func sslModesMapToTheMacModes() {
        let cases: [(TableProModels.SSLConfiguration.SSLMode, TableProPluginKit.SSLMode)] = [
            (.disable, .disabled), (.require, .required), (.verifyCa, .verifyCa), (.verifyFull, .verifyIdentity)
        ]
        for (iosMode, macMode) in cases {
            let ssl = DriverSSLConfiguration(
                mode: iosMode, caCertificatePath: "/ca.pem", clientCertificatePath: "/cert.pem", clientKeyPath: "/key.pem"
            )
            let mapped = ssl.pluginConfiguration
            #expect(mapped.mode == macMode)
            #expect(mapped.caCertificatePath == "/ca.pem")
            #expect(mapped.clientCertificatePath == "/cert.pem")
            #expect(mapped.clientKeyPath == "/key.pem")
        }
    }

    @Test("The Mac's Preferred reaches the plugin as Preferred, so the shared driver decides what it means")
    func preferredMapsToPreferred() {
        let ssl = DriverSSLConfiguration(mode: .require, isPreferred: true)
        #expect(ssl.pluginConfiguration.mode == .preferred)
    }

    @Test("Column types reach ClickHouse on iOS so repeated-hour DateTime edits and deletes match by toString")
    func dateTimeRowWritesCarryColumnTypes() throws {
        let details = [
            ColumnInfo(name: "ts", typeName: "DateTime('America/New_York')", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
            ColumnInfo(name: "hits", typeName: "UInt32", isNullable: false, ordinalPosition: 1)
        ]
        let locator = RowLocator(row: ["2024-11-03 01:00:00", "7"], keyValues: nil)
        let writer = driver()

        let updateBatch = try #require(try RowWriteBatch.update(
            table: "hourly", schema: nil, type: .clickhouse, driver: writer, columns: ["ts", "hits"],
            columnDetails: details, locator: locator, changes: [(column: "hits", value: "999")]
        ))
        guard case .driver(let updateWrites, _) = updateBatch else {
            Issue.record("expected ClickHouse driver writes")
            return
        }
        let update = try #require(updateWrites.first)
        #expect(update.statement.contains(
            "`ts` >= toDateTime64(?, 0) - INTERVAL 86400 SECOND"
                + " AND `ts` <= toDateTime64(?, 0) + INTERVAL 86400 SECOND"
                + " AND toString(`ts`) = ? AND `hits` = ?"
        ))
        #expect(update.parameters == ["999", "2024-11-03 01:00:00", "2024-11-03 01:00:00", "2024-11-03 01:00:00", "7"])

        let deleteBatch = try #require(try RowWriteBatch.deleteGroup(
            table: "hourly", schema: nil, columns: ["ts", "hits"], columnDetails: details,
            locators: [locator, locator], writer: writer
        ))
        guard case .driver(let deleteWrites, _) = deleteBatch else {
            Issue.record("expected ClickHouse driver writes")
            return
        }
        let delete = try #require(deleteWrites.first)
        #expect(deleteWrites.count == 1)
        #expect(delete.lookup?.rowCount == 2)
        #expect(delete.lookup?.query.contains("toString(`ts`) = ? AND `hits` = ? LIMIT 3") == true)
        #expect(delete.statement.contains("AND _part IN (?, ?)"))
    }

    @Test("matchingRowCount on ClickHouse uses the +/-1 day toString predicate for DateTime columns")
    func matchingRowCountUsesDateTimePredicate() async throws {
        nonisolated final class CaptureProtocol: URLProtocol, @unchecked Sendable {
            nonisolated(unsafe) static var body = ""
            nonisolated(unsafe) static var url = ""
            override class func canInit(with request: URLRequest) -> Bool { true }
            override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
            override func startLoading() {
                Self.url = request.url?.absoluteString ?? ""
                if let body = request.httpBody {
                    Self.body = String(decoding: body, as: UTF8.self)
                } else if let stream = request.httpBodyStream {
                    stream.open()
                    var data = Data()
                    var buffer = [UInt8](repeating: 0, count: 4_096)
                    while stream.hasBytesAvailable {
                        let read = stream.read(&buffer, maxLength: buffer.count)
                        if read > 0 { data.append(contentsOf: buffer[..<read]) } else { break }
                    }
                    stream.close()
                    Self.body = String(decoding: data, as: UTF8.self)
                }
                if let url = request.url,
                   let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil) {
                    client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                }
                client?.urlProtocol(self, didLoad: Data("1\nUInt8\n1\n1\n".utf8))
                client?.urlProtocolDidFinishLoading(self)
            }
            override func stopLoading() {}
        }

        let sessionConfig = URLSessionConfiguration.ephemeral
        sessionConfig.protocolClasses = [CaptureProtocol.self]
        let plugin = ClickHousePluginDriver(
            config: DriverConnectionConfig(
                host: "ch-dst.test", port: 8_123, username: "u", password: "p", database: "default"
            ),
            sessionConfiguration: sessionConfig
        )
        plugin.session = URLSession(configuration: sessionConfig)
        let writer = PluginRowWritingDriver(
            plugin: plugin, dialedHosts: [], rowIdentity: .everyColumn, readsOnly: { _ in true }
        )

        let count = try await writer.matchingRowCount(
            table: "hourly",
            schema: nil,
            columns: ["ts", "hits"],
            columnTypes: ["ts": "DateTime('America/New_York')", "hits": "UInt32"],
            row: ["2024-11-03 01:00:00", "7"],
            limit: 3
        )

        #expect(count == 2)
        #expect(CaptureProtocol.body.contains("`ts` >= toDateTime64({p1:String}, 0) - INTERVAL 86400 SECOND"))
        #expect(CaptureProtocol.body.contains("`ts` <= toDateTime64({p2:String}, 0) + INTERVAL 86400 SECOND"))
        #expect(CaptureProtocol.body.contains("toString(`ts`) = {p3:String} AND `hits` = {p4:String} LIMIT 3"))
        #expect(CaptureProtocol.url.contains("param_p1=2024-11-03%2001%3A00%3A00"))
        #expect(CaptureProtocol.url.contains("param_p4=7"))
    }
}
