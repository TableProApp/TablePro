import Foundation
import TableProInfluxDBCore
import TableProPluginKit

// Only the grid's own pages and exports stream: their columns are the measurement's, known before the first row. Flux
// and editor statements keep the collected read, whose columns are the union of everything that comes back.
extension InfluxDBPluginDriver {
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let remembered = streamedGrid(query) else { return collectedStream(query) }
        return PluginRowStream.makeBounded { continuation, abort in
            let producer = Task {
                do {
                    try await self.streamGrid(remembered, abort: abort, continuation: continuation)
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { producer.cancel() }
        }
    }

    // An InfluxQL read cut short has the columns of the series it read, as a Flux read has those of its tables.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        guard let byteLimit = context.resultByteLimit, parameters?.isEmpty ?? true else {
            return try await PluginParameterBinder.withHostContext(context) {
                try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
            }
        }
        if streamedGrid(query) != nil {
            return Self.classified(try await boundedQueryFromStream(query: query, rowCap: rowCap, context: context))
        }
        let (_, server) = try requireConnection()
        guard rememberedGrid(query) == nil else {
            return PluginBoundedStream.trimmed(try await execute(query: query), rowCap: rowCap, byteLimit: byteLimit)
        }
        let statement = try InfluxStatement.route(query, generation: server.generation)
        let rowLimit = rowCap.flatMap { $0 > 0 ? $0 : nil } ?? PluginRowLimits.emergencyMax
        switch (server.generation, statement.language) {
        case (.v3, _):
            return try await boundedCSVRead(statement, rowLimit: rowLimit, byteLimit: byteLimit)
        case (_, .flux):
            return try await boundedFluxRead(statement, rowLimit: rowLimit, byteLimit: byteLimit)
        default:
            return try await boundedInfluxQLRead(statement, rowLimit: rowLimit, byteLimit: byteLimit)
        }
    }

    // The body is the same one JSON document `execute` reads. `chunked` would split a series over several.
    private func boundedInfluxQLRead(
        _ statement: InfluxStatement,
        rowLimit: Int,
        byteLimit: Int
    ) async throws -> PluginQueryResult {
        let started = Date()
        let (connection, _, request) = try await queryRequest(statement)
        var reader = InfluxBoundedJSON(statement: statement.text, rowLimit: rowLimit, byteLimit: byteLimit)
        do {
            try await connection.stream(request) { chunk in
                reader.consume(chunk)
                if reader.isFinished { throw InfluxReadIsFull() }
            }
        } catch is InfluxReadIsFull {}
        let table = try reader.finish()
        let result = PluginQueryResult(
            columns: table.columns,
            columnTypeNames: table.typeNames,
            rows: Self.cells(table.rows),
            rowsAffected: 0,
            timing: PluginQueryTiming(total: Date().timeIntervalSince(started)),
            isTruncated: reader.isTruncated,
            columnMeta: Self.columnMeta(columns: table.columns, typeNames: table.typeNames)
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowLimit, byteLimit: byteLimit)
    }

    // Flux streams its CSV whether or not the request asks for chunks.
    private func boundedFluxRead(
        _ statement: InfluxStatement,
        rowLimit: Int,
        byteLimit: Int
    ) async throws -> PluginQueryResult {
        let started = Date()
        let (connection, _, request) = try await queryRequest(statement)
        var reader = InfluxBoundedFluxCSV(rowLimit: rowLimit, byteLimit: byteLimit)
        do {
            try await connection.stream(request) { chunk in
                try reader.consume(chunk)
                if reader.isFull { throw InfluxReadIsFull() }
            }
        } catch is InfluxReadIsFull {}
        let table = try reader.finish()
        return PluginQueryResult(
            columns: table.columns,
            columnTypeNames: table.typeNames,
            rows: Self.cells(table.rows),
            rowsAffected: 0,
            timing: PluginQueryTiming(total: Date().timeIntervalSince(started)),
            isTruncated: reader.isFull,
            columnMeta: Self.columnMeta(columns: table.columns, typeNames: table.typeNames)
        )
    }

    private func boundedCSVRead(
        _ statement: InfluxStatement,
        rowLimit: Int,
        byteLimit: Int
    ) async throws -> PluginQueryResult {
        let started = Date()
        let (connection, _, request) = try await queryRequest(statement, streamed: true)
        var reader = InfluxBoundedCSV(rowLimit: rowLimit, byteLimit: byteLimit)
        do {
            try await connection.stream(request) { chunk in
                try reader.consume(chunk)
                if reader.isFull { throw InfluxReadIsFull() }
            }
        } catch is InfluxReadIsFull {}
        let table = try reader.finish()
        return PluginQueryResult(
            columns: table.columns,
            columnTypeNames: table.typeNames,
            rows: Self.cells(table.rows),
            rowsAffected: 0,
            timing: PluginQueryTiming(total: Date().timeIntervalSince(started)),
            isTruncated: reader.isFull,
            columnMeta: Self.columnMeta(columns: table.columns, typeNames: table.typeNames)
        )
    }

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        guard streamedGrid(query) != nil else { return nil }
        return Self.classified(try await boundedQueryFromStream(query: query, rowCap: rowCap))
    }

    // A stream carries no column metadata, so the classification `execute` gives each column is added back.
    private static func classified(_ result: PluginQueryResult) -> PluginQueryResult {
        PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: 0,
            timing: result.timing,
            isTruncated: result.isTruncated,
            columnMeta: columnMeta(columns: result.columns, typeNames: result.columnTypeNames)
        )
    }

    private func streamedGrid(_ query: String) -> RememberedGridQuery? {
        guard let remembered = rememberedGrid(query), remembered.query.shape != .count else { return nil }
        return remembered
    }

    private func streamGrid(
        _ remembered: RememberedGridQuery,
        abort: PluginStreamAbort,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        guard !abort.isAborted else { throw CancellationError() }
        let (_, server) = try requireConnection()
        let (statement, schema) = try await gridStatementFromSchema(
            remembered.query,
            hostKinds: remembered.hostKinds,
            generation: server.generation
        )
        let (connection, current, request) = try await queryRequest(statement, streamed: true)
        guard !abort.isAborted else { throw CancellationError() }

        var decoder = InfluxGridStream(
            body: current.generation == .v3 ? .csv : .influxQLChunks,
            grid: remembered.query,
            schema: schema
        )
        var headerSent = false
        func send(_ batches: [InfluxResultTable]) async {
            for batch in batches {
                if !headerSent {
                    headerSent = true
                    continuation.yield(.header(PluginStreamHeader(columns: batch.columns, columnTypeNames: batch.typeNames)))
                }
                if !batch.rows.isEmpty {
                    _ = await PluginRowStream.deliver(.rows(Self.cells(batch.rows)), to: continuation)
                }
            }
        }
        try await connection.stream(request, holdsBack: true) { chunk in
            guard !abort.isAborted else { throw CancellationError() }
            let batches = try decoder.consume(chunk)
            await send(batches)
        }
        let rest = try decoder.finish()
        await send(rest)
    }

    // PluginKit's default stream, which the override above replaces for every statement.
    private func collectedStream(_ query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.make { continuation, abort in
            let producer = Task {
                do {
                    try Task.checkCancellation()
                    let result = try await self.execute(query: query)
                    continuation.yield(.header(PluginStreamHeader(
                        columns: result.columns,
                        columnTypeNames: result.columnTypeNames
                    )))
                    if !result.rows.isEmpty {
                        continuation.yield(.rows(result.rows))
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { producer.cancel() }
        }
    }
}

// Ends the body early once the reader holds all it may keep.
private struct InfluxReadIsFull: Error {}
