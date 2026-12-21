import Foundation

// What one read may still keep under `PluginStatementContext.resultByteLimit`. The row that crosses it is kept, and no
// row after it.
public struct PluginReadBudget: Sendable {
    private let byteLimit: Int?
    private var bytes = 0

    public init(byteLimit: Int?) {
        self.byteLimit = byteLimit
    }

    public var isSpent: Bool {
        byteLimit.map { bytes > $0 } ?? false
    }

    public mutating func keep(_ row: PluginRow) {
        guard byteLimit != nil else { return }
        for cell in row {
            switch cell {
            case .null: break
            case .text(let text): bytes += text.utf8.count
            case .bytes(let data): bytes += data.count
            }
        }
    }

    mutating func keepLeading(of rows: ArraySlice<PluginRow>) -> ArraySlice<PluginRow> {
        guard byteLimit != nil else { return rows }
        for index in rows.indices {
            keep(rows[index])
            if isSpent { return rows[...index] }
        }
        return rows
    }
}

/// Turns an incremental row stream into a capped `PluginQueryResult` without reading past the cap.
///
/// Truncation is decided by a batch overflowing the cap rather than by holding a row past it, so
/// `isTruncated` tells "there were exactly `rowCap` rows" apart from "there were more" without the
/// collector ever keeping the extra row. A driver that bounds its own fetch has to read one row
/// past the cap to draw the same distinction.
public enum PluginBoundedStream {
    @_disfavoredOverload
    public static func collect(
        _ stream: AsyncThrowingStream<PluginStreamElement, Error>,
        rowCap: Int,
        startedAt: Date
    ) async throws -> PluginQueryResult {
        try await collect(stream, rowCap: rowCap, startedAt: startedAt, serverElapsed: nil)
    }

    /// `serverElapsed` is the engine's own report where its protocol carries one. Streaming
    /// responses often send it as a trailer the client never sees, so it stays optional.
    public static func collect(
        _ stream: AsyncThrowingStream<PluginStreamElement, Error>,
        rowCap: Int,
        startedAt: Date,
        serverElapsed: TimeInterval?
    ) async throws -> PluginQueryResult {
        try await collect(
            stream, rowCap: max(rowCap, 1), byteLimit: nil, startedAt: startedAt, serverElapsed: serverElapsed
        )
    }

    // `rowCap` and `byteLimit` as the host passes them: no cap when nil or zero, and the row that crosses
    // `PluginStatementContext.resultByteLimit` is kept as the last one.
    public static func collect(
        _ stream: AsyncThrowingStream<PluginStreamElement, Error>,
        rowCap: Int?,
        byteLimit: Int?,
        startedAt: Date,
        serverElapsed: TimeInterval? = nil
    ) async throws -> PluginQueryResult {
        let cap = rowLimit(rowCap)
        var columns: [String] = []
        var columnTypeNames: [String] = []
        var columnOrigins: [PluginColumnOrigin?]?
        var rows: [PluginRow] = []
        rows.reserveCapacity(min(cap, 10_000))
        var truncated = false
        var budget = PluginReadBudget(byteLimit: byteLimit)
        var declaredLimit: Int?
        /// The first batch to arrive is the first row the server produced, which is the only part
        /// of a streamed read that separates the query's own cost from the cost of moving its rows.
        var firstRowTime: TimeInterval?

        for try await element in stream {
            switch element {
            case .header(let header):
                columns = header.columns
                columnTypeNames = header.columnTypeNames
                columnOrigins = header.columnOrigins
                declaredLimit = header.rowLimit
            case .rows(let batch):
                if firstRowTime == nil, !batch.isEmpty {
                    firstRowTime = Date().timeIntervalSince(startedAt)
                }
                let remaining = cap - rows.count
                rows.append(contentsOf: budget.keepLeading(of: batch.prefix(remaining)))
                truncated = batch.count > remaining || budget.isSpent
            }
            if truncated { break }
        }
        // A cancelled task ends the stream without an error, and the rows so far would pass for the whole result.
        if byteLimit != nil { try Task.checkCancellation() }
        // A stream that ended at the limit its header declared was cut there, below the cap.
        if let declaredLimit, rows.count >= declaredLimit {
            truncated = true
        }

        var result = PluginQueryResult(
            columns: columns,
            columnTypeNames: columnTypeNames,
            rows: rows,
            rowsAffected: 0,
            timing: PluginQueryTiming(
                total: Date().timeIntervalSince(startedAt),
                firstRow: firstRowTime ?? Date().timeIntervalSince(startedAt),
                server: serverElapsed
            ),
            isTruncated: truncated
        )
        result.columnOrigins = columnOrigins
        return result
    }

    // For a server that answers with the whole result: the same rows `collect` would have kept of it.
    public static func trimmed(_ result: PluginQueryResult, rowCap: Int?, byteLimit: Int?) -> PluginQueryResult {
        var budget = PluginReadBudget(byteLimit: byteLimit)
        let rows = budget.keepLeading(of: result.rows.prefix(rowLimit(rowCap)))
        guard rows.count < result.rows.count || budget.isSpent else { return result }
        var kept = PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: Array(rows),
            rowsAffected: result.rowsAffected,
            timing: result.timing,
            isTruncated: true,
            statusMessage: result.statusMessage,
            columnMeta: result.columnMeta
        )
        kept.rowLocators = result.rowLocators.map { Array($0.prefix(rows.count)) }
        kept.absentCells = result.absentCells?.filter { $0.key < rows.count }
        kept.exportDocuments = result.exportDocuments.map { Array($0.prefix(rows.count)) }
        kept.columnOrigins = result.columnOrigins
        return kept
    }

    private static func rowLimit(_ rowCap: Int?) -> Int {
        rowCap.flatMap { $0 > 0 ? $0 : nil } ?? PluginRowLimits.emergencyMax
    }
}
