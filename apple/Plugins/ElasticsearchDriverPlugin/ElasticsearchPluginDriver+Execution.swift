//
//  ElasticsearchPluginDriver+Execution.swift
//  ElasticsearchDriverPlugin
//
//  Query routing, search execution, and response rendering.
//

import Foundation
import os
import TableProDocumentPath
import TableProElasticsearchCore
import TableProPluginKit

extension ElasticsearchPluginDriver {
    func execute(query: String) async throws -> PluginQueryResult {
        try await execute(query: query, length: .display)
    }

    private func execute(
        query: String,
        length: ElasticsearchMappingFlattener.CellLength
    ) async throws -> PluginQueryResult {
        let startTime = Date()
        guard let conn = connection else { throw ElasticsearchError.notConnected }

        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)

        if trimmed.lowercased() == "select 1" {
            try await conn.ping()
            return PluginQueryResult(
                columns: ["ok"],
                columnTypeNames: ["integer"],
                rows: [[.text("1")]],
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(startTime)
            )
        }

        if ElasticsearchQueryBuilder.isTaggedQuery(trimmed) {
            return try await executeSearch(trimmed, conn: conn, length: length, startTime: startTime)
        }

        if ElasticsearchStatementGenerator.isTaggedStatement(trimmed) {
            return try await executeWrite(trimmed, conn: conn, startTime: startTime)
        }

        return try await executeConsole(trimmed, conn: conn, length: length, startTime: startTime)
    }

    // MARK: - Byte-Limited Reads

    // A search under a byte limit is read a page at a time and stops at the hit that crosses it. Any other request is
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
        if parameters == nil, let conn = connection {
            let startTime = Date()
            if ElasticsearchQueryBuilder.isTaggedQuery(trimmed) {
                return try await executeBoundedSearch(
                    trimmed, conn: conn, rowCap: rowCap, byteLimit: byteLimit, startTime: startTime
                )
            }
            if !ElasticsearchStatementGenerator.isTaggedStatement(trimmed),
               let request = ElasticsearchConsoleParser.parse(trimmed),
               let paging = ElasticsearchSearchPaging(method: request.method, path: request.path, body: request.body) {
                return try await executeBoundedConsoleSearch(
                    request, paging: paging, conn: conn, rowCap: rowCap, byteLimit: byteLimit, startTime: startTime
                )
            }
        }
        let whole = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        return PluginBoundedStream.trimmed(whole, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func executeBoundedSearch(
        _ query: String,
        conn: ElasticsearchConnection,
        rowCap: Int?,
        byteLimit: Int,
        startTime: Date
    ) async throws -> PluginQueryResult {
        let parsed = try parsedSearch(query)
        let mappingColumns = try await cachedMappingColumns(parsed.index)
        let fields = ElasticsearchMappingFlattener.fieldInfo(from: mappingColumns)
        let budget = PluginReadBudget(byteLimit: byteLimit)
        let window: ElasticsearchHitWindow<[String: Any], PluginReadBudget>
        if parsed.from + parsed.size <= Self.maxResultWindow {
            window = try await shallowHitWindow(
                ElasticsearchHitWindow(
                    skipping: 0, size: parsed.size, rowCap: rowCap, pageCeiling: Self.maxResultWindow, budget: budget
                ),
                parsed: parsed, fields: fields, mappingColumns: mappingColumns, conn: conn
            )
        } else {
            window = try await deepHitWindow(
                ElasticsearchHitWindow(
                    skipping: parsed.from, size: parsed.size, rowCap: rowCap,
                    pageCeiling: Self.deepPageBatchSize, budget: budget
                ),
                parsed: parsed, fields: fields, mappingColumns: mappingColumns, conn: conn
            )
        }
        rememberArrayText(in: window.hits, index: parsed.index, mappingColumns: mappingColumns)
        let result = renderHits(
            window.hits, mappingColumns: mappingColumns, fields: fields, length: .display, startTime: startTime,
            isTruncated: window.reachedByteLimit
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func shallowHitWindow(
        _ start: ElasticsearchHitWindow<[String: Any], PluginReadBudget>,
        parsed: ElasticsearchParsedSearch,
        fields: [String: ElasticsearchFieldInfo],
        mappingColumns: [ElasticsearchColumn],
        conn: ElasticsearchConnection
    ) async throws -> ElasticsearchHitWindow<[String: Any], PluginReadBudget> {
        var window = start
        let nestedParents = ElasticsearchMappingFlattener.nestedParents(from: mappingColumns)
        while !window.isFinished {
            try Task.checkCancellation()
            let size = window.nextPageSize
            var body = ElasticsearchQueryBuilder.searchBody(
                for: parsed, fields: fields, size: size, supportsCaseInsensitive: supportsCaseInsensitiveSearch
            )
            body["from"] = parsed.from + window.hits.count
            let response = try await conn.search(index: parsed.index, body: body)
            window.absorb(extractHits(response), asked: size) { hit in
                Self.hitBytes(hit, mappingColumns: mappingColumns, nestedParents: nestedParents)
            }
        }
        return window
    }

    private func deepHitWindow(
        _ start: ElasticsearchHitWindow<[String: Any], PluginReadBudget>,
        parsed: ElasticsearchParsedSearch,
        fields: [String: ElasticsearchFieldInfo],
        mappingColumns: [ElasticsearchColumn],
        conn: ElasticsearchConnection
    ) async throws -> ElasticsearchHitWindow<[String: Any], PluginReadBudget> {
        var window = start
        let nestedParents = ElasticsearchMappingFlattener.nestedParents(from: mappingColumns)
        let pit = ElasticsearchPointInTime(
            id: try await conn.openPointInTime(index: parsed.index, keepAlive: Self.pitKeepAlive)
        )
        do {
            var searchAfter: [Any]?
            while !window.isFinished {
                try Task.checkCancellation()
                let size = window.nextPageSize
                var body = ElasticsearchQueryBuilder.searchBody(
                    for: parsed, fields: fields, size: size,
                    tiebreaker: true, searchAfter: searchAfter, supportsCaseInsensitive: supportsCaseInsensitiveSearch
                )
                body["pit"] = ["id": pit.id, "keep_alive": Self.pitKeepAlive]
                body["track_total_hits"] = false
                if !window.nextPageNeedsDocuments { body["_source"] = false }
                let response = try await conn.search(index: nil, body: body)
                pit.adopt(from: response)
                let hits = extractHits(response)
                window.absorb(hits, asked: size) { hit in
                    Self.hitBytes(hit, mappingColumns: mappingColumns, nestedParents: nestedParents)
                }
                searchAfter = hits.last?["sort"] as? [Any]
                if searchAfter == nil { window.finish() }
            }
        } catch {
            await conn.closePointInTime(id: pit.id)
            throw error
        }
        await conn.closePointInTime(id: pit.id)
        return window
    }

    private func executeBoundedConsoleSearch(
        _ request: ElasticsearchConsoleRequest,
        paging: ElasticsearchSearchPaging,
        conn: ElasticsearchConnection,
        rowCap: Int?,
        byteLimit: Int,
        startTime: Date
    ) async throws -> PluginQueryResult {
        var window = ElasticsearchHitWindow<[String: Any], PluginReadBudget>(
            skipping: 0, size: paging.size, rowCap: rowCap, pageCeiling: Self.maxResultWindow,
            budget: PluginReadBudget(byteLimit: byteLimit)
        )
        var searchAfter: [Any]?
        var pointInTime: String?
        while !window.isFinished {
            try Task.checkCancellation()
            let size = window.nextPageSize
            guard let page = paging.request(
                from: paging.from + window.hits.count, size: size, searchAfter: searchAfter, pointInTime: pointInTime
            ) else {
                throw ElasticsearchError.invalidResponse("Invalid search request")
            }
            let response = try await conn.request(method: request.method, path: page.path, body: page.body)
            guard (200..<300).contains(response.statusCode) else {
                throw mapWriteError(response)
            }
            guard let json = response.json as? [String: Any], json["hits"] is [String: Any] else {
                return PluginBoundedStream.trimmed(
                    renderConsoleResponse(response, length: .display, startTime: startTime),
                    rowCap: rowCap, byteLimit: byteLimit
                )
            }
            let hits = extractHits(response)
            window.absorb(hits, asked: size) { hit in
                Self.hitBytes(hit, mappingColumns: [], nestedParents: [])
            }
            pointInTime = json["pit_id"] as? String ?? pointInTime
            if paging.continuesBySearchAfter {
                searchAfter = hits.last?["sort"] as? [Any]
                if searchAfter == nil { window.finish() }
            }
        }
        if ElasticsearchOperations.changesMapping(method: request.method) {
            invalidateMappingCache()
        }
        let result = renderHits(
            window.hits, mappingColumns: [], fields: [:], length: .display, startTime: startTime,
            isTruncated: window.reachedByteLimit
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    // The cells the grid shows for the hit, as `PluginReadBudget` counts them.
    private static func hitBytes(
        _ hit: [String: Any],
        mappingColumns: [ElasticsearchColumn],
        nestedParents: Set<String>
    ) -> Int {
        let columns = ElasticsearchMappingFlattener.columns(forHits: [hit], mappingColumns: mappingColumns)
        let row = ElasticsearchMappingFlattener.rows(
            forHits: [hit], columns: columns, nestedParents: nestedParents, length: .display
        ).first ?? []
        return row.reduce(0) { total, cell in
            switch cell {
            case .null: return total
            case .text(let text): return total + text.utf8.count
            case .bytes(let data): return total + data.count
            }
        }
    }

    // MARK: - Export

    /// Exports one index by paging it, yielding each batch instead of holding the whole index.
    ///
    /// The protocol default runs `execute` once and buffers the entire result, which is fine for a
    /// grid page and not for an export. Anything that is not an export tag keeps that default.
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let index = ElasticsearchOperations.decodeExport(query) else {
            return defaultStreamRows(query: query)
        }
        return PluginRowStream.makeBounded { continuation, abort in
            let task = Task {
                do {
                    try await self.streamIndex(index, continuation: continuation)
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { task.cancel() }
        }
    }

    /// A point-in-time pins the index for the whole export, so a document written while it runs
    /// cannot shift the sort and be exported twice or skipped. `search_after` walks it, which is the
    /// only way past the 10,000 `max_result_window` ceiling.
    ///
    /// A reader slower than the cluster would otherwise outlive the point-in-time's keep-alive.
    private func streamIndex(
        _ index: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        guard let conn = connection else { throw ElasticsearchError.notConnected }
        let mappingColumns = try await cachedMappingColumns(index)
        let fields = ElasticsearchMappingFlattener.fieldInfo(from: mappingColumns)
        let nestedParents = ElasticsearchMappingFlattener.nestedParents(from: mappingColumns)
        let parsed = ElasticsearchParsedSearch(
            index: index, from: 0, size: Self.deepPageBatchSize, sorts: [], filters: [], logicMode: "AND"
        )

        let pit = ElasticsearchPointInTime(id: try await conn.openPointInTime(index: index, keepAlive: Self.pitKeepAlive))
        defer { Task { await conn.closePointInTime(id: pit.id) } }

        var columns: [String]?
        var searchAfter: [Any]?
        while true {
            try Task.checkCancellation()
            var body = ElasticsearchQueryBuilder.searchBody(
                for: parsed, fields: fields, size: Self.deepPageBatchSize,
                tiebreaker: true, searchAfter: searchAfter, supportsCaseInsensitive: supportsCaseInsensitiveSearch
            )
            body["pit"] = ["id": pit.id, "keep_alive": Self.pitKeepAlive]
            body["track_total_hits"] = false
            let response = try await conn.searchPointInTime(body: body)
            pit.adopt(from: response)
            let hits = extractHits(response)
            guard !hits.isEmpty else { break }

            /// The columns are settled once, from the mapping plus the first batch, because a
            /// stream has one header and a later batch holding a field the first did not must not
            /// widen it.
            if columns == nil {
                let resolved = ElasticsearchMappingFlattener.columns(forHits: hits, mappingColumns: mappingColumns)
                columns = resolved
                let header = PluginStreamElement.header(PluginStreamHeader(
                    columns: resolved,
                    columnTypeNames: resolved.map { exportTypeName($0, fields: fields) },
                    estimatedRowCount: nil
                ))
                guard try await deliver(header, to: continuation, renewing: pit, on: conn) else { return }
            }
            if let resolved = columns {
                let rows = PluginStreamElement.rows(ElasticsearchMappingFlattener.rows(
                    forHits: hits, columns: resolved, nestedParents: nestedParents, length: .whole
                ))
                guard try await deliver(rows, to: continuation, renewing: pit, on: conn) else { return }
            }

            searchAfter = hits.last?["sort"] as? [Any]
            if hits.count < Self.deepPageBatchSize || searchAfter == nil { break }
        }

        if columns == nil {
            let resolved = ElasticsearchMappingFlattener.columns(forHits: [], mappingColumns: mappingColumns)
            let header = PluginStreamElement.header(PluginStreamHeader(
                columns: resolved,
                columnTypeNames: resolved.map { exportTypeName($0, fields: fields) },
                estimatedRowCount: nil
            ))
            _ = try await deliver(header, to: continuation, renewing: pit, on: conn)
        }
    }

    private func deliver(
        _ element: PluginStreamElement,
        to continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation,
        renewing pit: ElasticsearchPointInTime,
        on conn: ElasticsearchConnection
    ) async throws -> Bool {
        try await PluginRowStream.deliver(element, to: continuation, keepingAliveEvery: Self.pitRenewalInterval) {
            pit.adopt(from: try await conn.renewPointInTime(id: pit.id, keepAlive: Self.pitKeepAlive))
        }
    }

    private func exportTypeName(_ column: String, fields: [String: ElasticsearchFieldInfo]) -> String {
        switch column {
        case ElasticsearchMappingFlattener.idColumn, ElasticsearchMappingFlattener.indexColumn:
            return "keyword"
        case ElasticsearchMappingFlattener.scoreColumn:
            return "float"
        default:
            return fields[column]?.type ?? ""
        }
    }

    private func defaultStreamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream(bufferingPolicy: .unbounded) { continuation in
            let task = Task {
                do {
                    let result = try await self.execute(query: query, length: .whole)
                    continuation.yield(.header(PluginStreamHeader(
                        columns: result.columns,
                        columnTypeNames: result.columnTypeNames,
                        estimatedRowCount: nil
                    )))
                    if !result.rows.isEmpty { continuation.yield(.rows(result.rows)) }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { @Sendable _ in task.cancel() }
        }
    }

    // MARK: - Search

    private func executeSearch(
        _ query: String,
        conn: ElasticsearchConnection,
        length: ElasticsearchMappingFlattener.CellLength,
        startTime: Date
    ) async throws -> PluginQueryResult {
        let parsed = try parsedSearch(query)

        let mappingColumns = try await cachedMappingColumns(parsed.index)
        let fields = ElasticsearchMappingFlattener.fieldInfo(from: mappingColumns)

        Self.logger.debug("""
        executeSearch index=\(parsed.index, privacy: .private(mask: .hash)) from=\(parsed.from) size=\(parsed.size) \
        logic=\(parsed.logicMode, privacy: .public) \
        filters=\(parsed.filters.map { "\($0.column) \($0.op) \($0.value)" }.joined(separator: " | "), privacy: .private) \
        sorts=\(parsed.sorts.map { "\($0.column) \($0.ascending ? "asc" : "desc")" }.joined(separator: " | "), privacy: .private(mask: .hash)) \
        fieldInfoCount=\(fields.count) \
        fields=\(fields.map { "\($0.key):\($0.value.type)\($0.value.hasKeywordSubfield ? "+kw" : "")" }.sorted().joined(separator: ","), privacy: .private(mask: .hash))
        """)

        let hits = try await fetchHits(index: parsed.index, parsed: parsed, fields: fields, conn: conn)
        rememberArrayText(in: hits, index: parsed.index, mappingColumns: mappingColumns)

        return renderHits(hits, mappingColumns: mappingColumns, fields: fields, length: length, startTime: startTime)
    }

    private func parsedSearch(_ query: String) throws -> ElasticsearchParsedSearch {
        let (base, appendedSorts) = ElasticsearchQueryBuilder.extractOrderBy(query)
        guard let parsedBase = ElasticsearchQueryBuilder.parseSearch(base) else {
            throw ElasticsearchError.invalidResponse("Invalid search request")
        }
        return appendedSorts.isEmpty ? parsedBase : ElasticsearchParsedSearch(
            index: parsedBase.index, from: parsedBase.from, size: parsedBase.size,
            sorts: appendedSorts, filters: parsedBase.filters, logicMode: parsedBase.logicMode
        )
    }

    private func fetchHits(
        index: String,
        parsed: ElasticsearchParsedSearch,
        fields: [String: ElasticsearchFieldInfo],
        conn: ElasticsearchConnection
    ) async throws -> [[String: Any]] {
        if parsed.from + parsed.size <= Self.maxResultWindow {
            var body = ElasticsearchQueryBuilder.searchBody(
                for: parsed, fields: fields, size: parsed.size, supportsCaseInsensitive: supportsCaseInsensitiveSearch
            )
            body["from"] = parsed.from
            Self.logger.debug("POST /\(index, privacy: .private(mask: .hash))/_search body=\(Self.jsonString(body), privacy: .private)")
            let response = try await conn.search(index: index, body: body)
            let hits = extractHits(response)
            Self.logger.debug("_search returned \(hits.count) hit(s) for index=\(index, privacy: .private(mask: .hash))")
            return hits
        }
        return try await deepFetchHits(index: index, parsed: parsed, fields: fields, conn: conn)
    }

    private func deepFetchHits(
        index: String,
        parsed: ElasticsearchParsedSearch,
        fields: [String: ElasticsearchFieldInfo],
        conn: ElasticsearchConnection
    ) async throws -> [[String: Any]] {
        let pit = ElasticsearchPointInTime(id: try await conn.openPointInTime(index: index, keepAlive: Self.pitKeepAlive))
        do {
            let hits = try await collectDeepHits(parsed: parsed, fields: fields, pit: pit, conn: conn)
            await conn.closePointInTime(id: pit.id)
            return hits
        } catch {
            await conn.closePointInTime(id: pit.id)
            throw error
        }
    }

    private func collectDeepHits(
        parsed: ElasticsearchParsedSearch,
        fields: [String: ElasticsearchFieldInfo],
        pit: ElasticsearchPointInTime,
        conn: ElasticsearchConnection
    ) async throws -> [[String: Any]] {
        var searchAfter: [Any]?
        var walk = ElasticsearchDeepPageWalk<[String: Any]>(
            from: parsed.from, size: parsed.size, batchSize: Self.deepPageBatchSize
        )

        while !walk.isFinished {
            try Task.checkCancellation()
            var body = ElasticsearchQueryBuilder.searchBody(
                for: parsed, fields: fields, size: Self.deepPageBatchSize,
                tiebreaker: true, searchAfter: searchAfter, supportsCaseInsensitive: supportsCaseInsensitiveSearch
            )
            body["pit"] = ["id": pit.id, "keep_alive": Self.pitKeepAlive]
            body["track_total_hits"] = false
            if !walk.nextBatchNeedsDocuments { body["_source"] = false }
            let response = try await conn.search(index: nil, body: body)
            pit.adopt(from: response)
            let hits = extractHits(response)
            walk.absorb(hits)
            searchAfter = hits.last?["sort"] as? [Any]
        }

        return walk.page
    }

    // MARK: - Write

    private func executeWrite(
        _ statement: String,
        conn: ElasticsearchConnection,
        startTime: Date
    ) async throws -> PluginQueryResult {
        guard let decoded = ElasticsearchStatementGenerator.decode(statement) else {
            throw ElasticsearchError.invalidResponse("Invalid write request")
        }
        let request = try await alignedToStoredDocument(decoded, conn: conn)

        let response = try await conn.request(method: request.method, path: request.path, body: request.body)
        guard (200..<300).contains(response.statusCode) else {
            if response.statusCode == 409, let reason = Self.conflictReason(for: decoded) {
                throw ElasticsearchError.serverError(reason)
            }
            throw mapWriteError(response)
        }

        let outcome = (response.json as? [String: Any])?["result"] as? String ?? "ok"
        return PluginQueryResult(
            columns: ["result"],
            columnTypeNames: ["keyword"],
            rows: [[.text(outcome)]],
            rowsAffected: 1,
            executionTime: Date().timeIntervalSince(startTime)
        )
    }

    // A partial update merges by literal key, so a field the document spells `a.b` and one it
    // spells `{"a": {"b": ...}}` need different requests. Only the stored document says which.
    private func alignedToStoredDocument(
        _ request: ElasticsearchWriteRequest,
        conn: ElasticsearchConnection
    ) async throws -> ElasticsearchWriteRequest {
        guard let path = ElasticsearchStatementGenerator.storedDocumentPath(for: request) else { return request }
        let response = try await conn.request(method: "GET", path: path)
        guard response.statusCode == 200,
              let json = response.json as? [String: Any],
              let stored = json["_source"] as? [String: Any]
        else { return request }
        do {
            return try ElasticsearchStatementGenerator.aligned(
                request,
                toStored: stored,
                seqNo: (json["_seq_no"] as? NSNumber)?.intValue,
                primaryTerm: (json["_primary_term"] as? NSNumber)?.intValue
            )
        } catch let failure as DocumentPathPlacement.InsideArray {
            throw ElasticsearchError.serverError(String(
                format: String(localized: "“%@” is a field of an array of objects in this document. Change it with a query."),
                failure.path
            ))
        }
    }

    private static func conflictReason(for request: ElasticsearchWriteRequest) -> String? {
        if ElasticsearchStatementGenerator.isCreateOnly(request) {
            return String(localized: "A document with this _id already exists.")
        }
        guard !request.leafPaths.isEmpty else { return nil }
        return String(localized: "The document changed on the server after it was read. Refresh and try again.")
    }

    // MARK: - Console

    private func executeConsole(
        _ input: String,
        conn: ElasticsearchConnection,
        length: ElasticsearchMappingFlattener.CellLength,
        startTime: Date
    ) async throws -> PluginQueryResult {
        guard let request = ElasticsearchConsoleParser.parse(input) else {
            throw ElasticsearchError.invalidResponse(
                String(localized: "Enter a request like: GET /my-index/_search")
            )
        }

        let response = try await conn.request(method: request.method, path: request.path, body: request.body)
        guard (200..<300).contains(response.statusCode) else {
            throw mapWriteError(response)
        }
        if ElasticsearchOperations.changesMapping(method: request.method) {
            invalidateMappingCache()
        }
        return renderConsoleResponse(response, length: length, startTime: startTime)
    }

    private func renderConsoleResponse(
        _ response: ElasticsearchResponse,
        length: ElasticsearchMappingFlattener.CellLength,
        startTime: Date
    ) -> PluginQueryResult {
        if let json = response.json as? [String: Any],
           json["hits"] is [String: Any],
           json["aggregations"] == nil,
           json["suggest"] == nil {
            let hits = extractHits(response)
            return renderHits(hits, mappingColumns: [], fields: [:], length: length, startTime: startTime)
        }
        if let rows = response.json as? [[String: Any]] {
            return renderObjects(rows, length: length, startTime: startTime)
        }
        return renderRawJson(response, startTime: startTime)
    }

    // MARK: - Rendering

    private func renderHits(
        _ hits: [[String: Any]],
        mappingColumns: [ElasticsearchColumn],
        fields: [String: ElasticsearchFieldInfo],
        length: ElasticsearchMappingFlattener.CellLength,
        startTime: Date,
        isTruncated: Bool = false
    ) -> PluginQueryResult {
        let columns = ElasticsearchMappingFlattener.columns(forHits: hits, mappingColumns: mappingColumns)
        let rows = ElasticsearchMappingFlattener.rows(
            forHits: hits,
            columns: columns,
            nestedParents: ElasticsearchMappingFlattener.nestedParents(from: mappingColumns),
            length: length
        )
        let typeNames = columns.map { column -> String in
            switch column {
            case ElasticsearchMappingFlattener.idColumn, ElasticsearchMappingFlattener.indexColumn:
                return "keyword"
            case ElasticsearchMappingFlattener.scoreColumn:
                return "float"
            default:
                return fields[column]?.type ?? ""
            }
        }
        var result = PluginQueryResult(
            columns: columns,
            columnTypeNames: typeNames,
            rows: rows,
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: isTruncated,
            columnMeta: ElasticsearchTypeClassification.columnMeta(columns: columns, typeNames: typeNames)
        )
        result.rowLocators = hits.map { ElasticsearchDocumentLocator(hit: $0)?.locator }
        return result
    }

    private func renderObjects(
        _ objects: [[String: Any]],
        length: ElasticsearchMappingFlattener.CellLength,
        startTime: Date
    ) -> PluginQueryResult {
        let columns = ElasticsearchMappingFlattener.unionColumns(fromSources: objects)
        let rows = objects.map { object -> [PluginCellValue] in
            let flat = ElasticsearchMappingFlattener.flattenSource(object, length: length)
            return columns.map { flat[$0] ?? .null }
        }
        return PluginQueryResult(
            columns: columns.isEmpty ? ["response"] : columns,
            columnTypeNames: columns.isEmpty ? ["json"] : columns.map { _ in "" },
            rows: columns.isEmpty ? [] : rows,
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(startTime)
        )
    }

    private func renderRawJson(_ response: ElasticsearchResponse, startTime: Date) -> PluginQueryResult {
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

    static func jsonString(_ object: [String: Any]) -> String {
        guard JSONSerialization.isValidJSONObject(object),
              let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]),
              let string = String(data: data, encoding: .utf8)
        else { return "<unserializable>" }
        return string
    }

    private func extractHits(_ response: ElasticsearchResponse) -> [[String: Any]] {
        guard let json = response.json as? [String: Any],
              let hitsObject = json["hits"] as? [String: Any],
              let hits = hitsObject["hits"] as? [[String: Any]]
        else { return [] }
        return hits
    }

    private func mapWriteError(_ response: ElasticsearchResponse) -> ElasticsearchError {
        let reason = (response.json as? [String: Any]).flatMap { json -> String? in
            if let error = json["error"] as? [String: Any] {
                return [error["type"] as? String, error["reason"] as? String]
                    .compactMap { $0 }.joined(separator: ": ")
            }
            return json["error"] as? String
        }
        if response.statusCode == 401 || response.statusCode == 403 {
            return .authFailed(reason ?? "Access denied")
        }
        return .serverError(reason ?? "HTTP \(response.statusCode)")
    }
}

extension PluginReadBudget: @retroactive ElasticsearchReadBudget {}
