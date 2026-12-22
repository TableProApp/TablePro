import Foundation

// What one read may still keep under `PluginStatementContext.resultByteLimit`. The row that crosses it is kept, and no
// row after it.
public struct PluginReadBudget: Sendable {
    // Before a row is kept nothing says how large one is, so a first page stays small.
    public static let firstPageRows = 16

    private let byteLimit: Int?
    private var bytes = 0
    private var rows = 0

    public init(byteLimit: Int?) {
        self.byteLimit = byteLimit
    }

    public var isSpent: Bool {
        byteLimit.map { bytes > $0 } ?? false
    }

    public mutating func keep(_ row: PluginRow) {
        rows += 1
        guard byteLimit != nil else { return }
        for cell in row {
            switch cell {
            case .null: break
            case .text(let text): bytes += text.utf8.count
            case .bytes(let data): bytes += data.count
            }
        }
    }

    // For a driver that measures its own records before they become rows: the UTF-8 length of the text and the length
    // of the binary values one holds.
    public mutating func keep(rowOfBytes size: Int) {
        rows += 1
        bytes = bytes.addingReportingOverflow(max(0, size)).partialValue
    }

    // How many rows to ask a server for when its reply to each request arrives whole: `firstPageRows` before any row
    // is kept, then what the bytes still left hold at the mean size of the rows kept so far, and one more, so the page
    // reaches the row that crosses the limit. Never more than `maximum`, nor less than one.
    public func nextPageSize(maximum: Int) -> Int {
        let ceiling = max(1, maximum)
        guard let byteLimit else { return ceiling }
        guard rows > 0 else { return min(ceiling, Self.firstPageRows) }
        guard bytes > 0 else { return ceiling }
        let left = Double(max(0, byteLimit - bytes))
        let estimate = (left / (Double(bytes) / Double(rows))).rounded(.up) + 1
        return estimate < Double(ceiling) ? max(1, Int(estimate)) : ceiling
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

    // For a server that answers each request whole: asks `read(limit, offset)` for pages sized by the rows kept so far,
    // until the cap, the byte limit or a short page, and keeps what `collect` would of the whole result. Every page runs
    // the statement again, so it suits a read whose rows come in the same order from one run to the next.
    public static func collectPages(
        rowCap: Int?,
        byteLimit: Int?,
        maximumPage: Int,
        read: (_ limit: Int, _ offset: Int) async throws -> PluginQueryResult
    ) async throws -> PluginQueryResult {
        let cap = rowLimit(rowCap)
        var budget = PluginReadBudget(byteLimit: byteLimit)
        var rows: [PluginRow] = []
        var first: PluginQueryResult?
        var offset = 0
        while true {
            try Task.checkCancellation()
            // One row past the cap tells a cut result from one that had exactly that many.
            let room = cap.subtractingReportingOverflow(rows.count).partialValue.addingReportingOverflow(1)
            let limit = max(1, min(budget.nextPageSize(maximum: maximumPage), room.overflow ? .max : room.partialValue))
            let page = try await read(limit, offset)
            if first == nil { first = page }
            for row in page.rows {
                rows.append(row)
                budget.keep(row)
                if budget.isSpent || rows.count > cap { break }
            }
            offset = offset.addingReportingOverflow(page.rows.count).partialValue
            if budget.isSpent || rows.count > cap || page.rows.count < limit { break }
        }
        guard let first else { return .empty }
        var whole = PluginQueryResult(
            columns: first.columns,
            columnTypeNames: first.columnTypeNames,
            rows: rows,
            rowsAffected: first.rowsAffected,
            timing: first.timing,
            isTruncated: false,
            statusMessage: first.statusMessage,
            columnMeta: first.columnMeta
        )
        whole.columnOrigins = first.columnOrigins
        return trimmed(whole, rowCap: rowCap, byteLimit: byteLimit)
    }

    // For a statement whose pages could come from different runs in different orders, such as an ORDER BY with ties,
    // `random()` or rows written in between: asks `read(limit)` for the leading rows, and while they end neither the
    // result, the cap nor the byte limit, runs it again from its first row for as many as the bytes left suggest, at
    // least twice as many. Everything kept comes from one run.
    public static func collectRerunning(
        rowCap: Int?,
        byteLimit: Int?,
        read: (_ limit: Int) async throws -> PluginQueryResult
    ) async throws -> PluginQueryResult {
        let cap = rowLimit(rowCap)
        // One row past the cap tells a cut result from one that had exactly that many.
        let ceiling = cap.addingReportingOverflow(1).overflow ? Int.max : cap + 1
        var limit = min(PluginReadBudget.firstPageRows, ceiling)
        while true {
            try Task.checkCancellation()
            let run = try await read(limit)
            var budget = PluginReadBudget(byteLimit: byteLimit)
            var kept = 0
            for row in run.rows {
                kept += 1
                budget.keep(row)
                if budget.isSpent || kept > cap { break }
            }
            if budget.isSpent || kept > cap || run.rows.count < limit || limit >= ceiling {
                return trimmed(run, rowCap: rowCap, byteLimit: byteLimit)
            }
            let doubled = limit.multipliedReportingOverflow(by: 2)
            let wanted = kept.addingReportingOverflow(budget.nextPageSize(maximum: ceiling))
            limit = min(ceiling, max(doubled.overflow ? .max : doubled.partialValue, wanted.overflow ? .max : wanted.partialValue))
        }
    }

    private static func rowLimit(_ rowCap: Int?) -> Int {
        rowCap.flatMap { $0 > 0 ? $0 : nil } ?? PluginRowLimits.emergencyMax
    }
}
