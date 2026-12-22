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

    @Test("The first page is small, and later pages ask for what the bytes left hold, plus the row that crosses")
    func pageSizeFollowsTheRowsKept() {
        var budget = PluginReadBudget(byteLimit: 1_000)
        #expect(budget.nextPageSize(maximum: 500) == PluginReadBudget.firstPageRows)
        #expect(budget.nextPageSize(maximum: 4) == 4)
        for _ in 0 ..< 10 { budget.keep(rowOfBytes: 10) }
        #expect(budget.nextPageSize(maximum: 500) == 91)
        #expect(budget.nextPageSize(maximum: 50) == 50)
        budget.keep(rowOfBytes: 1_000)
        #expect(budget.isSpent)
        #expect(budget.nextPageSize(maximum: 500) == 1)
    }

    @Test("Without a limit, or with rows that hold no bytes, a page is as large as allowed")
    func pageSizeWithoutAMeasure() {
        #expect(PluginReadBudget(byteLimit: nil).nextPageSize(maximum: 300) == 300)
        var nulls = PluginReadBudget(byteLimit: 10)
        nulls.keep([.null, .null])
        #expect(nulls.nextPageSize(maximum: 300) == 300)
        #expect(nulls.nextPageSize(maximum: 0) == 1)
    }

    @Test("A row the driver measured counts as a kept row does")
    func measuredRowsCount() {
        var measured = PluginReadBudget(byteLimit: 8)
        measured.keep(rowOfBytes: 4)
        measured.keep(rowOfBytes: 4)
        #expect(!measured.isSpent)
        measured.keep(rowOfBytes: 1)
        #expect(measured.isSpent)
        var unlimited = PluginReadBudget(byteLimit: nil)
        unlimited.keep(rowOfBytes: .max)
        #expect(!unlimited.isSpent)
    }

    // A server that answers each request whole, over `rows`, recording what each request asked for.
    private final class PagedServer: @unchecked Sendable {
        let rows: [PluginRow]
        private(set) var asked: [[Int]] = []

        init(rows: [PluginRow]) {
            self.rows = rows
        }

        func read(limit: Int, offset: Int) -> PluginQueryResult {
            asked.append([limit, offset])
            let page = Array(rows.dropFirst(offset).prefix(limit))
            return PluginQueryResult(columns: ["a", "b"], columnTypeNames: ["TEXT", "BLOB"], rows: page, rowsAffected: 0, executionTime: 0)
        }

        func collect(rowCap: Int?, byteLimit: Int?, maximumPage: Int = 1_000) async throws -> PluginQueryResult {
            try await PluginBoundedStream.collectPages(rowCap: rowCap, byteLimit: byteLimit, maximumPage: maximumPage) {
                self.read(limit: $0, offset: $1)
            }
        }
    }

    @Test("Pages read from a server keep what a read of the whole answer keeps, and stop at the row that crosses")
    func pagesStopAtTheLimit() async throws {
        let server = PagedServer(rows: Array(repeating: Self.row, count: 200))
        let result = try await server.collect(rowCap: nil, byteLimit: 100)
        #expect(result.rows.count == 26)
        #expect(result.isTruncated)
        #expect(result.columns == ["a", "b"])
        #expect(server.asked == [[PluginReadBudget.firstPageRows, 0], [10, 16]])
    }

    @Test("Pages stop at the row cap, reading one row past it, and a short page ends a whole answer")
    func pagesStopAtTheCap() async throws {
        let capped = PagedServer(rows: Array(repeating: Self.row, count: 50))
        let cut = try await capped.collect(rowCap: 10, byteLimit: 1_000)
        #expect(cut.rows.count == 10)
        #expect(cut.isTruncated)
        #expect(capped.asked == [[11, 0]])

        let exact = PagedServer(rows: Array(repeating: Self.row, count: 10))
        let whole = try await exact.collect(rowCap: 10, byteLimit: 1_000)
        #expect(whole.rows.count == 10)
        #expect(!whole.isTruncated)

        let small = PagedServer(rows: Array(repeating: Self.row, count: 3))
        let all = try await small.collect(rowCap: nil, byteLimit: nil, maximumPage: 2)
        #expect(all.rows.count == 3)
        #expect(!all.isTruncated)
        #expect(small.asked == [[2, 0], [2, 2]])
    }

    @Test("An empty answer keeps its columns")
    func emptyPages() async throws {
        let server = PagedServer(rows: [])
        let result = try await server.collect(rowCap: nil, byteLimit: 10)
        #expect(result.rows.isEmpty)
        #expect(result.columns == ["a", "b"])
        #expect(!result.isTruncated)
    }

    // A server whose every run of the statement returns its rows in another order, recording each run's limit.
    private final class ReorderingServer: @unchecked Sendable {
        let rows: [PluginRow]
        private(set) var asked: [Int] = []

        init(count: Int) {
            rows = (0 ..< count).map { [.text(String(format: "r%03d", $0)), .bytes(Data([1, 2]))] }
        }

        func run(_ index: Int) -> [PluginRow] {
            guard !rows.isEmpty else { return [] }
            let turn = index % rows.count
            return Array(rows[turn...] + rows[..<turn])
        }

        func collect(rowCap: Int?, byteLimit: Int?) async throws -> PluginQueryResult {
            try await PluginBoundedStream.collectRerunning(rowCap: rowCap, byteLimit: byteLimit) { limit in
                let rows = Array(self.run(self.asked.count).prefix(limit))
                self.asked.append(limit)
                return PluginQueryResult(columns: ["a", "b"], columnTypeNames: ["TEXT", "BLOB"], rows: rows, rowsAffected: 0, executionTime: 0)
            }
        }
    }

    @Test("A statement run again for more rows keeps the rows of its last run only, up to the row that crosses")
    func rerunKeepsOneRun() async throws {
        let server = ReorderingServer(count: 200)
        let result = try await server.collect(rowCap: nil, byteLimit: 100)
        #expect(server.asked == [PluginReadBudget.firstPageRows, 32])
        #expect(result.rows == Array(server.run(1).prefix(17)))
        #expect(result.isTruncated)
        #expect(result.columns == ["a", "b"])
    }

    @Test("A rerun stops one row past the cap, and a run shorter than its limit ends a whole answer")
    func rerunStopsAtTheCap() async throws {
        let capped = ReorderingServer(count: 50)
        let cut = try await capped.collect(rowCap: 10, byteLimit: 1_000)
        #expect(cut.rows.count == 10)
        #expect(cut.isTruncated)
        #expect(capped.asked == [11])

        let exact = ReorderingServer(count: 10)
        let whole = try await exact.collect(rowCap: 10, byteLimit: 1_000)
        #expect(whole.rows.count == 10)
        #expect(!whole.isTruncated)

        let short = ReorderingServer(count: 20)
        let all = try await short.collect(rowCap: nil, byteLimit: 1_000)
        #expect(all.rows == short.run(1))
        #expect(!all.isTruncated)
        #expect(short.asked == [16, 168])

        let empty = ReorderingServer(count: 0)
        let none = try await empty.collect(rowCap: nil, byteLimit: 10)
        #expect(none.rows.isEmpty)
        #expect(none.columns == ["a", "b"])
        #expect(empty.asked == [16])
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
