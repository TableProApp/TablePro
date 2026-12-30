import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import Testing

@Suite(.timeLimit(.minutes(1)))
struct MySQLCellKeyTests {
    // The server sends BIT 53 as the byte 0x35, which read as text is "5", another row's key.
    @Test("A BIT key names its own row when a cut value is read back")
    func bitKeyIsItsNumber() async throws {
        let scan = "SELECT n FROM flags"
        let server = try FakeMySQLServer(
            identity: nil, streamsRowsStarting: scan, streamedRows: 1, streamedBit: 0x35
        )
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = MySQLDriver(
            host: "127.0.0.1", port: server.port, user: "app", password: "app-password", database: "",
            databaseType: .mysql
        )
        try await driver.connect()

        let options = StreamOptions(
            textTruncationBytes: 1, lazyContext: LazyContext(table: "flags", primaryKeyColumns: ["n"])
        )
        var refs: [CellRef?] = []
        for try await element in driver.executeStreaming(query: scan, options: options) {
            if case .row(let row) = element { refs += row.cells.map(\.fullValueRef) }
        }
        try await driver.disconnect()
        _ = await session

        #expect(refs == [CellRef(table: "flags", column: "n", primaryKey: [PrimaryKeyComponent(column: "n", value: "53")])])
    }
}
