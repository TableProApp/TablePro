import Foundation
import TableProPluginKit
import Testing

struct PluginReadByteLimitTests {
    private let header = PluginStreamHeader(columns: ["a", "b"], columnTypeNames: ["TEXT", "BLOB"], estimatedRowCount: nil)

    private func stream(_ batches: [[PluginRow]]) -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream { continuation in
            continuation.yield(.header(header))
            for batch in batches { continuation.yield(.rows(batch)) }
            continuation.finish()
        }
    }

    private func collect(
        _ batches: [[PluginRow]], rowCap: Int? = nil, byteLimit: Int?
    ) async throws -> PluginQueryResult {
        try await PluginBoundedStream.collect(
            stream(batches), rowCap: rowCap, byteLimit: byteLimit, startedAt: Date()
        )
    }

    // Two bytes of text and two of binary.
    private static let row: PluginRow = [.text("é"), .bytes(Data([1, 2]))]

    @Test("The row that crosses the limit is kept, and none after it, in the same batch or a later one")
    func crossingRowIsTheLast() async throws {
        let oneBatch = try await collect([Array(repeating: Self.row, count: 5)], byteLimit: 9)
        #expect(oneBatch.rows.count == 3)
        #expect(oneBatch.isTruncated)

        let rowByRow = try await collect(Array(repeating: [Self.row], count: 5), byteLimit: 9)
        #expect(rowByRow.rows.count == 3)
        #expect(rowByRow.isTruncated)
    }

    @Test("Rows that only reach the limit are a whole result")
    func reachingTheLimitIsWhole() async throws {
        let result = try await collect([[Self.row, Self.row]], byteLimit: 8)
        #expect(result.rows.count == 2)
        #expect(!result.isTruncated)
    }

    @Test("A NULL counts nothing")
    func nullCountsNothing() async throws {
        let result = try await collect([Array(repeating: [.null, .null], count: 50)], byteLimit: 0)
        #expect(result.rows.count == 50)
        #expect(!result.isTruncated)
    }

    @Test("The row cap still holds under a byte limit, and whichever comes first ends the read")
    func rowCapAndByteLimit() async throws {
        let rows = Array(repeating: Self.row, count: 5)
        #expect(try await collect([rows], rowCap: 2, byteLimit: 1_000).rows.count == 2)
        #expect(try await collect([rows], rowCap: 4, byteLimit: 5).rows.count == 2)
    }

    @Test("No cap and no limit reads every row", arguments: [nil, 0] as [Int?])
    func noBounds(rowCap: Int?) async throws {
        let result = try await collect([Array(repeating: Self.row, count: 5)], rowCap: rowCap, byteLimit: nil)
        #expect(result.rows.count == 5)
        #expect(!result.isTruncated)
    }

    @Test("A read past its limit ends the stream it reads, so the producer stops")
    func limitStopsTheProducer() async throws {
        let aborted = AsyncStream<Void>.makeStream()
        let header = header
        let result = try await PluginBoundedStream.collect(
            PluginRowStream.make { continuation, abort in
                abort.onAbort { aborted.continuation.finish() }
                continuation.yield(.header(header))
                continuation.yield(.rows([Self.row]))
            },
            rowCap: nil,
            byteLimit: 1,
            startedAt: Date()
        )
        #expect(result.rows.count == 1)
        for await _ in aborted.stream {}
    }

    @Test("A whole answer is cut to the rows a read of its stream keeps")
    func trimmedMatchesCollect() async throws {
        let rows = Array(repeating: Self.row, count: 5)
        var whole = PluginQueryResult(
            columns: header.columns,
            columnTypeNames: header.columnTypeNames,
            rows: rows,
            rowsAffected: 7,
            executionTime: 1,
            statusMessage: "done"
        )
        whole.rowLocators = ["0", "1", "2", "3", "4"]
        whole.absentCells = [1: [0], 4: [1]]

        let cut = PluginBoundedStream.trimmed(whole, rowCap: nil, byteLimit: 9)
        #expect(cut.rows == rows.prefix(3).map { $0 })
        #expect(cut.isTruncated)
        #expect(cut.rowsAffected == 7)
        #expect(cut.statusMessage == "done")
        #expect(cut.rowLocators == ["0", "1", "2"])
        #expect(cut.absentCells == [1: [0]])

        #expect(PluginBoundedStream.trimmed(whole, rowCap: 2, byteLimit: nil).rows.count == 2)
        let untouched = PluginBoundedStream.trimmed(whole, rowCap: 5, byteLimit: 20)
        #expect(untouched.rows.count == 5)
        #expect(!untouched.isTruncated)
    }

    @Test("A driver that knows batches without a context still gets one sent with it")
    func batchContextFallsBack() async throws {
        let driver = BatchDriver()
        let result = try await driver.executeBatch(
            query: "SELECT 1", rowCap: 3, parameters: nil, context: PluginStatementContext(resultByteLimit: 1)
        )
        #expect(result != nil)
        #expect(driver.rowCaps == [3])
    }
}

private final class BatchDriver: PluginDatabaseDriver, @unchecked Sendable {
    let supportsSchemas = false
    let supportsTransactions = false
    let currentSchema: String? = nil
    let serverVersion: String? = nil
    private let lock = NSLock()
    private var caps: [Int?] = []

    var rowCaps: [Int?] { lock.withLock { caps } }

    func connect() async throws {}
    func disconnect() {}
    func ping() async throws {}

    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func executeBatch(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginBatchResult? {
        lock.withLock { caps.append(rowCap) }
        return PluginBatchResult(
            resultSets: [], rowsAffected: 0, errors: [], discardedResultSetCount: 0, executionTime: 0
        )
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] { [] }
    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] { [] }
    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] { [] }
    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] { [] }
    func fetchTableDDL(table: String, schema: String?) async throws -> String { "" }
    func fetchViewDefinition(view: String, schema: String?) async throws -> String { "" }
    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        PluginTableMetadata(tableName: table)
    }
    func fetchDatabases() async throws -> [String] { [] }
    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        PluginDatabaseMetadata(name: database)
    }
}
