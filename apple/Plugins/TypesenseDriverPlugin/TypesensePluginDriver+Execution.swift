//
//  TypesensePluginDriver+Execution.swift
//  TypesenseDriverPlugin
//
//  Query routing, search execution, and response rendering.
//

import Foundation
import os
import TableProPluginKit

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

    // A search under a byte limit asks for its leading documents, and again for more while they fall short of the
    // limit. An export is read a line at a time. Both keep the document that crosses the limit. Any other request is
    // answered in one reply, which is read whole and cut.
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
        if parameters == nil, let connection = try? requireConnection() {
            let startTime = Date()
            if TypesenseQueryBuilder.isTaggedQuery(trimmed) {
                return try await executeBoundedSearch(
                    trimmed, connection: connection, rowCap: rowCap, byteLimit: byteLimit, startTime: startTime
                )
            }
            if !TypesenseStatementGenerator.isTaggedStatement(trimmed),
               let request = TypesenseConsoleParser.parse(trimmed) {
                if request.method == "GET", TypesenseOperations.isExportPath(request.path),
                   let result = try await executeBoundedExport(
                       request.path, connection: connection, rowCap: rowCap, byteLimit: byteLimit, startTime: startTime
                   ) {
                    return result
                }
                if let paging = TypesenseSearchPaging(method: request.method, path: request.path) {
                    return try await executeBoundedConsoleSearch(
                        paging, connection: connection, rowCap: rowCap, byteLimit: byteLimit, startTime: startTime
                    )
                }
            }
        }
        let whole = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        return PluginBoundedStream.trimmed(whole, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func executeBoundedSearch(
        _ query: String,
        connection: TypesenseConnection,
        rowCap: Int?,
        byteLimit: Int,
        startTime: Date
    ) async throws -> PluginQueryResult {
        let search = try await searchPlan(query)
        let parsed = search.parsed
        let columns = search.collection.columns
        return try await rerunningSearch(
            count: parsed.limit, rowCap: rowCap, byteLimit: byteLimit, fields: search.collection.fieldsByName,
            startTime: startTime, columns: { _ in columns }
        ) { count in
            // The same searches the whole read sends for its leading `count` documents.
            try await fetchDocuments(
                parsed: TypesenseParsedSearch(
                    collection: parsed.collection, offset: parsed.offset, limit: count,
                    sorts: parsed.sorts, filters: parsed.filters, logicMode: parsed.logicMode
                ),
                filterBy: search.filterBy, sortBy: search.sortBy, connection: connection
            )
        }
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

    private func executeBoundedConsoleSearch(
        _ paging: TypesenseSearchPaging,
        connection: TypesenseConnection,
        rowCap: Int?,
        byteLimit: Int,
        startTime: Date
    ) async throws -> PluginQueryResult {
        var answer: TypesenseResponse?
        let result = try await rerunningSearch(
            count: paging.count, rowCap: rowCap, byteLimit: byteLimit, fields: [:], startTime: startTime,
            columns: { TypesenseSchema.unionColumns(fromDocuments: $0) }
        ) { count in
            let response = try await connection.request(method: "GET", path: paging.path(limit: count))
            guard response.isSuccess else { throw connection.mapError(response, fallback: "Request failed") }
            guard let found = searchResult(in: response.json) else {
                answer = response
                return []
            }
            return hits(in: found)
        }
        guard let answer else { return result }
        return PluginBoundedStream.trimmed(
            renderConsoleResponse(answer, length: .display, startTime: startTime), rowCap: rowCap, byteLimit: byteLimit
        )
    }

    // Searches separated by a write, a tie in the sort or a `_rand()` sort each order documents their own way, so every
    // run asks again from the user's first document and only the last run is kept. `read` asks for the leading `count`
    // documents.
    private func rerunningSearch(
        count: Int,
        rowCap: Int?,
        byteLimit: Int,
        fields: [String: TypesenseField],
        startTime: Date,
        columns: ([[String: Any]]) -> [String],
        read: (_ count: Int) async throws -> [[String: Any]]
    ) async throws -> PluginQueryResult {
        var documents: [[String: Any]] = []
        var asked: Int?
        var lastRun = PluginQueryResult.empty
        let kept = try await PluginBoundedStream.collectRerunning(rowCap: rowCap, byteLimit: byteLimit) { limit in
            let wanted = min(limit, count)
            // A run that already asked for the user's whole count is the answer; asking again would only repeat it.
            if wanted == asked { return lastRun }
            asked = wanted
            if wanted > 0 {
                documents = try await read(wanted)
            }
            lastRun = render(
                documents: documents, columns: columns(documents), fields: fields, length: .display,
                startTime: startTime
            )
            return lastRun
        }
        let shown = Array(documents.prefix(kept.rows.count))
        return render(
            documents: shown, columns: columns(shown), fields: fields, length: .display, startTime: startTime,
            isTruncated: kept.isTruncated
        )
    }

    // The cells the grid shows for the document, as `PluginReadBudget` counts them.
    private static func documentBytes(_ document: [String: Any]) -> Int {
        TypesenseSchema.flatten(document, length: .display).values.reduce(0) { total, cell in
            switch cell {
            case .null: return total
            case .text(let text): return total + text.utf8.count
            case .bytes(let data): return total + data.count
            }
        }
    }

    // MARK: - Search

    private struct SearchPlan {
        let parsed: TypesenseParsedSearch
        let collection: TypesenseCollection
        let filterBy: String?
        let sortBy: String?
    }

    private func searchPlan(_ query: String) async throws -> SearchPlan {
        let (base, appendedSorts) = TypesenseQueryBuilder.extractOrderBy(query)
        guard let parsedBase = TypesenseQueryBuilder.parseSearch(base) else {
            throw TypesenseError.invalidResponse("Invalid search request")
        }
        let parsed = appendedSorts.isEmpty ? parsedBase : parsedBase.replacingSorts(appendedSorts)
        let collection = try await cachedCollection(parsed.collection)
        let fields = collection.fieldsByName
        return SearchPlan(
            parsed: parsed,
            collection: collection,
            filterBy: try TypesenseFilterBuilder.expression(
                filters: parsed.filters, logicMode: parsed.logicMode, fields: fields
            ),
            sortBy: TypesenseQueryBuilder.sortBy(parsed.sorts, fields: fields)
        )
    }

    private func executeSearch(
        _ query: String,
        connection: TypesenseConnection,
        length: TypesenseSchema.CellLength,
        startTime: Date
    ) async throws -> PluginQueryResult {
        let search = try await searchPlan(query)
        let parsed = search.parsed
        let collection = search.collection
        let fields = collection.fieldsByName
        let filterBy = search.filterBy
        let sortBy = search.sortBy

        Self.logger.debug("""
        executeSearch collection=\(parsed.collection, privacy: .private(mask: .hash)) \
        offset=\(parsed.offset) limit=\(parsed.limit) \
        filterBy=\(filterBy ?? "<none>", privacy: .private) sortBy=\(sortBy ?? "<none>", privacy: .private)
        """)

        let documents = try await fetchDocuments(
            parsed: parsed, filterBy: filterBy, sortBy: sortBy, connection: connection
        )
        return render(
            documents: documents, columns: collection.columns, fields: fields, length: length, startTime: startTime
        )
    }

    /// A page larger than 250 rows becomes several searches, and one `multi_search` carries up to
    /// 50 of them, so a 1,000-row page is a single round trip.
    private func fetchDocuments(
        parsed: TypesenseParsedSearch,
        filterBy: String?,
        sortBy: String?,
        connection: TypesenseConnection
    ) async throws -> [[String: Any]] {
        let chunks = TypesenseQueryBuilder.chunks(offset: parsed.offset, limit: parsed.limit)
        var documents: [[String: Any]] = []

        for batch in TypesenseQueryBuilder.batches(chunks) {
            try Task.checkCancellation()
            let searches = batch.map {
                TypesenseQueryBuilder.searchBody(
                    collection: parsed.collection, chunk: $0, filterBy: filterBy, sortBy: sortBy
                )
            }
            let results = try await connection.multiSearch(searches)
            var exhausted = results.count < batch.count
            for (chunk, result) in zip(batch, results) {
                let page = hits(in: result)
                documents += page
                if page.count < chunk.limit { exhausted = true }
            }
            if exhausted { break }
        }

        return documents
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
        startTime: Date
    ) async throws -> PluginQueryResult {
        guard let request = TypesenseConsoleParser.parse(input) else {
            throw TypesenseError.invalidResponse(
                String(localized: "Enter a request like: GET /collections")
            )
        }

        let response = try await connection.request(
            method: request.method, path: request.path, body: request.body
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
            return render(documents: documents, columns: columns, fields: [:], length: length, startTime: startTime)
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
