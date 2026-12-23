//
//  TypesensePluginDriver+Execution.swift
//  TypesenseDriverPlugin
//
//  Query routing, search execution, and response rendering.
//

import Foundation
import os
import TableProPluginKit
import TableProWireIO

extension TypesensePluginDriver {
    func execute(query: String) async throws -> PluginQueryResult {
        try await execute(query: query, length: .display)
    }

    private func execute(query: String, length: TypesenseSchema.CellLength) async throws -> PluginQueryResult {
        let startTime = Date()
        let connection = try requireConnection()
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)

        if trimmed.lowercased() == "select 1" {
            try await connection.ping()
            return PluginQueryResult(
                columns: ["ok"],
                columnTypeNames: ["int32"],
                rows: [[.text("1")]],
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(startTime)
            )
        }

        if TypesenseQueryBuilder.isTaggedQuery(trimmed) {
            return try await executeSearch(trimmed, connection: connection, length: length, startTime: startTime)
        }

        if TypesenseStatementGenerator.isTaggedStatement(trimmed) {
            return try await executeWrite(trimmed, connection: connection, startTime: startTime)
        }

        return try await executeConsole(trimmed, connection: connection, length: length, startTime: startTime)
    }

    // MARK: - Byte-Limited Reads

    // A read under a byte limit keeps the row that crosses it. An export is read a line at a time, and the reply to a
    // search only up to that hit. A search is not paged: its rows are rendered from the hits, and hits that render none
    // would end the read early. Any other reply is read whole.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await PluginParameterBinder.withHostContext(context) {
            guard let byteLimit = context.resultByteLimit else {
                return try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
            }
            return try await executeBounded(query, parameters: parameters, rowCap: rowCap, byteLimit: byteLimit)
        }
    }

    private func executeBounded(
        _ query: String,
        parameters: [PluginCellValue]?,
        rowCap: Int?,
        byteLimit: Int
    ) async throws -> PluginQueryResult {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if parameters == nil, let connection = try? requireConnection(),
           !TypesenseStatementGenerator.isTaggedStatement(trimmed) {
            let startTime = Date()
            if TypesenseQueryBuilder.isTaggedQuery(trimmed) {
                let result = try await executeSearch(
                    trimmed, connection: connection, length: .display, startTime: startTime
                ) { columns in
                    Self.hitLimit(rowCap: rowCap, byteLimit: byteLimit, columns: columns)
                }
                return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
            }
            if let request = TypesenseConsoleParser.parse(trimmed), request.method == "GET" {
                if TypesenseOperations.isExportPath(request.path),
                   let result = try await executeBoundedExport(
                       request.path, connection: connection, rowCap: rowCap, byteLimit: byteLimit, startTime: startTime
                   ) {
                    return result
                }
                if TypesenseOperations.isSearchPath(request.path) {
                    let result = try await executeConsole(
                        trimmed, connection: connection, length: .display, startTime: startTime,
                        limit: Self.hitLimit(rowCap: rowCap, byteLimit: byteLimit, columns: nil)
                    )
                    return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
                }
            }
        }
        let whole = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        return PluginBoundedStream.trimmed(whole, rowCap: rowCap, byteLimit: byteLimit)
    }

    // An export answers JSONL for the whole collection, so it is read a line at a time and left once the limit is
    // reached. The console shows fewer than two lines as JSON, so a second line is read before that is decided. Nil
    // for a line that is not a JSON object: the console shows such a reply whole, so it is read whole.
    private func executeBoundedExport(
        _ path: String,
        connection: TypesenseConnection,
        rowCap: Int?,
        byteLimit: Int,
        startTime: Date
    ) async throws -> PluginQueryResult? {
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil } ?? PluginRowLimits.emergencyMax
        var budget = PluginReadBudget(byteLimit: byteLimit)
        var documents: [[String: Any]] = []
        var unreadable = false
        try await connection.streamLines(path: path) { document in
            guard let document else {
                unreadable = true
                return false
            }
            documents.append(document)
            budget.keep(rowOfBytes: Self.documentBytes(document))
            return documents.count < 2 || (!budget.isSpent && documents.count <= cap)
        }
        if unreadable { return nil }
        let result = documents.count < 2
            ? renderConsoleResponse(
                TypesenseResponse(statusCode: 200, json: documents.first, rawText: ""), length: .display,
                startTime: startTime
            )
            : render(
                documents: documents, columns: TypesenseSchema.unionColumns(fromDocuments: documents), fields: [:],
                length: .display, startTime: startTime, isTruncated: budget.isSpent
            )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    // A search answers its hits at the top, and `multi_search` those of each search under `results`. `columns` are the
    // grid's own when it knows them, so a field it does not show is not counted.
    private static func hitLimit(rowCap: Int?, byteLimit: Int, columns: [String]?) -> JSONReplyLimit {
        JSONReplyLimit(
            rowArrays: [[.member("hits")], [.member("results"), .anyElement, .member("hits")]],
            rowCap: rowCap,
            byteLimit: byteLimit
        ) { hit in
            let json = (try? JSONSerialization.jsonObject(with: hit)) as? [String: Any]
            return (json?["document"] as? [String: Any]).flatMap { document in
                guard let columns else {
                    // `include_fields` can leave a document with nothing to show. The columns come from the ones that
                    // have something, so an empty one is kept without ending the read.
                    let cells = TypesenseSchema.flatten(document, length: .display).values
                    return cells.isEmpty ? nil : cellBytes(cells)
                }
                let row = TypesenseSchema.rows(for: [document], columns: columns, length: .display).first
                return cellBytes(row ?? [])
            }
        }
    }

    // The cells the grid shows for the document, as `PluginReadBudget` counts them.
    private static func documentBytes(_ document: [String: Any]) -> Int {
        cellBytes(TypesenseSchema.flatten(document, length: .display).values)
    }

    private static func cellBytes(_ cells: some Sequence<PluginCellValue>) -> Int {
        cells.reduce(0) { total, cell in
            switch cell {
            case .null: return total
            case .text(let text): return total + text.utf8.count
            case .bytes(let data): return total + data.count
            }
        }
    }

    // MARK: - Search

    private func executeSearch(
        _ query: String,
        connection: TypesenseConnection,
        length: TypesenseSchema.CellLength,
        startTime: Date,
        limitedTo limit: (_ columns: [String]) -> JSONReplyLimit? = { _ in nil }
    ) async throws -> PluginQueryResult {
        let (base, appendedSorts) = TypesenseQueryBuilder.extractOrderBy(query)
        guard let parsedBase = TypesenseQueryBuilder.parseSearch(base) else {
            throw TypesenseError.invalidResponse("Invalid search request")
        }
        let parsed = appendedSorts.isEmpty ? parsedBase : parsedBase.replacingSorts(appendedSorts)

        let collection = try await cachedCollection(parsed.collection)
        let fields = collection.fieldsByName
        let filterBy = try TypesenseFilterBuilder.expression(
            filters: parsed.filters, logicMode: parsed.logicMode, fields: fields
        )
        let sortBy = TypesenseQueryBuilder.sortBy(parsed.sorts, fields: fields)

        Self.logger.debug("""
        executeSearch collection=\(parsed.collection, privacy: .private(mask: .hash)) \
        offset=\(parsed.offset) limit=\(parsed.limit) \
        filterBy=\(filterBy ?? "<none>", privacy: .private) sortBy=\(sortBy ?? "<none>", privacy: .private)
        """)

        let (documents, isCut) = try await fetchDocuments(
            parsed: parsed, filterBy: filterBy, sortBy: sortBy, connection: connection, limit: limit(collection.columns)
        )
        return render(
            documents: documents, columns: collection.columns, fields: fields, length: length, startTime: startTime,
            isTruncated: isCut
        )
    }

    /// A page larger than 250 rows becomes several searches, and one `multi_search` carries up to
    /// 50 of them, so a 1,000-row page is a single round trip.
    private func fetchDocuments(
        parsed: TypesenseParsedSearch,
        filterBy: String?,
        sortBy: String?,
        connection: TypesenseConnection,
        limit: JSONReplyLimit?
    ) async throws -> (documents: [[String: Any]], isCut: Bool) {
        let chunks = TypesenseQueryBuilder.chunks(offset: parsed.offset, limit: parsed.limit)
        var documents: [[String: Any]] = []
        var limitLeft = limit

        for batch in TypesenseQueryBuilder.batches(chunks) {
            try Task.checkCancellation()
            let searches = batch.map {
                TypesenseQueryBuilder.searchBody(
                    collection: parsed.collection, chunk: $0, filterBy: filterBy, sortBy: sortBy
                )
            }
            let (results, limited) = try await connection.multiSearch(searches, limit: limitLeft)
            var exhausted = results.count < batch.count
            for (chunk, result) in zip(batch, results) {
                let page = hits(in: result)
                documents += page
                if page.count < chunk.limit { exhausted = true }
            }
            if limited?.isCut == true { return (documents, true) }
            if exhausted { break }
            if let limited { limitLeft = limitLeft?.less(rows: limited.rows, bytes: limited.bytes) }
        }

        return (documents, false)
    }

    // MARK: - Streaming Export

    // Export reads the collection's JSONL endpoint a line at a time, so a collection larger than memory still exports
    // and the 250-hit search ceiling never applies. Anything else runs as an ordinary query, handed over in one batch.
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.makeBounded { continuation, abort in
            let task = Task {
                do {
                    try await self.performStreamRows(query: query, continuation: continuation)
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { task.cancel() }
        }
    }

    private func performStreamRows(
        query: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        guard let collection = TypesenseOperations.decodeExport(query) else {
            let result = try await execute(query: query, length: .whole)
            continuation.yield(.header(PluginStreamHeader(
                columns: result.columns,
                columnTypeNames: result.columnTypeNames,
                estimatedRowCount: nil
            )))
            if !result.rows.isEmpty { continuation.yield(.rows(result.rows)) }
            continuation.finish()
            return
        }

        let connection = try requireConnection()
        let schema = try await cachedCollection(collection)
        let columns = schema.columns
        continuation.yield(.header(PluginStreamHeader(
            columns: columns,
            columnTypeNames: TypesenseSchema.typeNames(for: columns, fields: schema.fieldsByName),
            estimatedRowCount: schema.numDocuments
        )))

        var batch: [[String: Any]] = []
        try await connection.streamExport(collection: collection) { document in
            batch.append(document)
            guard batch.count >= Self.exportBatchSize else { return true }
            _ = await PluginRowStream.deliver(.rows(TypesenseSchema.rows(for: batch, columns: columns, length: .whole)), to: continuation)
            batch.removeAll(keepingCapacity: true)
            return true
        }
        if !batch.isEmpty {
            _ = await PluginRowStream.deliver(.rows(TypesenseSchema.rows(for: batch, columns: columns, length: .whole)), to: continuation)
        }
        continuation.finish()
    }

    // MARK: - Write

    private func executeWrite(
        _ statement: String,
        connection: TypesenseConnection,
        startTime: Date
    ) async throws -> PluginQueryResult {
        guard let request = TypesenseStatementGenerator.decode(statement) else {
            throw TypesenseError.invalidResponse("Invalid write request")
        }

        let response = try await connection.request(
            method: request.method, path: request.path, body: request.body
        )
        guard response.isSuccess else { throw connection.mapError(response, fallback: "Write failed") }

        let id = (response.json as? [String: Any])?[TypesenseSchema.idColumn] as? String
        return PluginQueryResult(
            columns: [TypesenseSchema.idColumn],
            columnTypeNames: ["string"],
            rows: [[TypesenseSchema.cell(id, length: .display)]],
            rowsAffected: 1,
            executionTime: Date().timeIntervalSince(startTime)
        )
    }

    // MARK: - Console

    private func executeConsole(
        _ input: String,
        connection: TypesenseConnection,
        length: TypesenseSchema.CellLength,
        startTime: Date,
        limit: JSONReplyLimit? = nil
    ) async throws -> PluginQueryResult {
        guard let request = TypesenseConsoleParser.parse(input) else {
            throw TypesenseError.invalidResponse(
                String(localized: "Enter a request like: GET /collections")
            )
        }

        let response = try await connection.request(
            method: request.method, path: request.path, body: request.body, limit: limit
        )
        guard response.isSuccess else { throw connection.mapError(response, fallback: "Request failed") }
        return renderConsoleResponse(response, length: length, startTime: startTime)
    }

    private func renderConsoleResponse(
        _ response: TypesenseResponse,
        length: TypesenseSchema.CellLength,
        startTime: Date
    ) -> PluginQueryResult {
        if let result = searchResult(in: response.json) {
            let documents = hits(in: result)
            let columns = TypesenseSchema.unionColumns(fromDocuments: documents)
            return render(
                documents: documents, columns: columns, fields: [:], length: length, startTime: startTime,
                isTruncated: response.limited?.isCut ?? false
            )
        }
        if let objects = response.json as? [[String: Any]] {
            return render(
                documents: objects,
                columns: TypesenseSchema.unionColumns(fromDocuments: objects),
                fields: [:],
                length: length,
                startTime: startTime
            )
        }
        if let lines = jsonLines(in: response) {
            return render(
                documents: lines,
                columns: TypesenseSchema.unionColumns(fromDocuments: lines),
                fields: [:],
                length: length,
                startTime: startTime
            )
        }
        return renderRawJson(response, startTime: startTime)
    }

    // MARK: - Rendering

    private func render(
        documents: [[String: Any]],
        columns: [String],
        fields: [String: TypesenseField],
        length: TypesenseSchema.CellLength,
        startTime: Date,
        isTruncated: Bool = false
    ) -> PluginQueryResult {
        guard !columns.isEmpty else {
            return PluginQueryResult(
                columns: ["response"],
                columnTypeNames: ["json"],
                rows: [],
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(startTime),
                isTruncated: isTruncated
            )
        }
        return PluginQueryResult(
            columns: columns,
            columnTypeNames: TypesenseSchema.typeNames(for: columns, fields: fields),
            rows: TypesenseSchema.rows(for: documents, columns: columns, length: length),
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: isTruncated
        )
    }

    private func renderRawJson(_ response: TypesenseResponse, startTime: Date) -> PluginQueryResult {
        let pretty: String
        if let json = response.json,
           JSONSerialization.isValidJSONObject(json),
           let data = try? JSONSerialization.data(withJSONObject: json, options: [.prettyPrinted, .sortedKeys]),
           let string = String(data: data, encoding: .utf8) {
            pretty = string
        } else {
            pretty = response.rawText
        }
        return PluginQueryResult(
            columns: ["response"],
            columnTypeNames: ["json"],
            rows: [[.text(pretty)]],
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(startTime)
        )
    }

    // MARK: - Helpers

    /// A search answers with `hits` at the top level. A `multi_search` wraps one such object per
    /// search, so a single-search body renders as a grid and a batch stays raw JSON, having no one
    /// result set to show.
    private func searchResult(in json: Any?) -> [String: Any]? {
        guard let object = json as? [String: Any] else { return nil }
        if object["hits"] is [[String: Any]] { return object }
        guard let results = object["results"] as? [[String: Any]], results.count == 1,
              results[0]["hits"] is [[String: Any]]
        else { return nil }
        return results[0]
    }

    private func hits(in result: [String: Any]) -> [[String: Any]] {
        guard let entries = result["hits"] as? [[String: Any]] else { return [] }
        return entries.compactMap { $0["document"] as? [String: Any] }
    }

    /// `GET /collections/:c/documents/export` answers JSONL, which is not valid JSON as a whole.
    private func jsonLines(in response: TypesenseResponse) -> [[String: Any]]? {
        let lines = response.rawText
            .split(separator: "\n", omittingEmptySubsequences: true)
            .map { $0.trimmingCharacters(in: .whitespaces) }
        guard lines.count > 1 else { return nil }

        var documents: [[String: Any]] = []
        for line in lines {
            guard let data = line.data(using: .utf8),
                  let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else { return nil }
            documents.append(object)
        }
        return documents
    }
}
