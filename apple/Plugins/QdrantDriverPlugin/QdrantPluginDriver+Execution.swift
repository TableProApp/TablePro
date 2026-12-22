import Foundation
import TableProPluginKit
import TableProQdrantClient
import TableProQdrantCore

extension QdrantPluginDriver {
    static let exportPageSize = 500

    func execute(query: String) async throws -> PluginQueryResult {
        let started = Date()
        let client = try requireClient()
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)

        if trimmed.lowercased() == "select 1" {
            try await client.ping()
            return PluginQueryResult(
                columns: ["ok"],
                columnTypeNames: ["integer"],
                rows: [[.text("1")]],
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(started)
            )
        }
        if let request = QdrantBrowseQuery.parse(trimmed) {
            return try await executeBrowse(request, client: client, started: started)
        }
        if let check = QdrantInsertCheck.decode(trimmed) {
            let response = try await client.execute(QdrantConsoleRequest(
                method: "POST",
                path: "/collections/\(QdrantPathEncoding.segment(check.collection))/points",
                body: try QdrantJSON.text(["ids": [check.id], "with_payload": true, "with_vector": true])
            ))
            let point = QdrantPoint.list(fromResponse: response.json)?.first
            let missed = !QdrantInsertCheck.landed(point, payload: check.payload, vectors: check.vectors)
            return PluginQueryResult(
                columns: [QdrantSchema.idColumn],
                columnTypeNames: ["id"],
                rows: missed ? [[QdrantJSON.displayText(check.id).map(PluginCellValue.text) ?? .null]] : [],
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(started)
            )
        }
        if let request = QdrantConsoleParser.parse(trimmed) {
            return try await executeConsole(request, client: client, started: started)
        }
        throw QdrantError.malformedResponse(
            String(localized: "Enter a request like GET /collections or POST /collections/docs/points/query.")
        )
    }

    // MARK: - Byte-Limited Reads

    // A browse or a scroll under a byte limit is read a page at a time and stops at the point that crosses it. Any
    // other request is answered in one reply, which is read whole and cut.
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
        if parameters == nil, let client = try? requireClient() {
            let started = Date()
            if let request = QdrantBrowseQuery.parse(trimmed) {
                return try await boundedBrowse(
                    request, client: client, rowCap: rowCap, byteLimit: byteLimit, started: started
                )
            }
            if QdrantInsertCheck.decode(trimmed) == nil,
               let request = QdrantConsoleParser.parse(trimmed),
               let paging = QdrantScrollPaging(request) {
                return try await boundedScroll(
                    request, paging: paging, client: client, rowCap: rowCap, byteLimit: byteLimit, started: started
                )
            }
        }
        let whole = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        return PluginBoundedStream.trimmed(whole, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func boundedBrowse(
        _ request: QdrantBrowseRequest,
        client: QdrantClient,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult {
        let collection = try await collection(request.collection)
        let filter = try QdrantFilterBuilder.filter(request.filters, logicMode: request.logicMode)
        let plan = try QdrantSortPlan.resolve(request.sorts)
        let measured = QdrantSchema.columns(for: collection).map(\.name)
        var window = QdrantReadWindow<QdrantPoint, PluginReadBudget>(
            limit: request.limit, rowCap: rowCap, pageCeiling: QdrantClient.walkBatchSize,
            budget: PluginReadBudget(byteLimit: byteLimit)
        )
        let paging = self.paging
        try await window.fill(from: request.offset, read: { offset, limit in
            switch plan {
            case .byID:
                return try await client.pointPage(
                    collection: request.collection, filter: filter, offset: offset, limit: limit
                )
            case .byPayload(let column, let key, let ascending):
                return try await client.sortedPage(
                    collection: request.collection, filter: filter, column: column, key: key, ascending: ascending,
                    offset: offset, limit: limit, cache: paging
                )
            }
        }, bytes: { point in point.cellBytes(columns: measured) })
        let points = window.items
        let typed = collection.including(points, addingKeys: false)
        if typed != collection {
            remember(typed)
        }
        let columns = QdrantSchema.columns(for: typed).map(\.name)
        let result = render(
            points, columns: columns, collection: typed, started: started, isTruncated: window.reachedByteLimit
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func boundedScroll(
        _ request: QdrantConsoleRequest,
        paging: QdrantScrollPaging,
        client: QdrantClient,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult {
        var window = QdrantReadWindow<QdrantPoint, PluginReadBudget>(
            limit: paging.limit, rowCap: rowCap, pageCeiling: QdrantClient.walkBatchSize,
            budget: PluginReadBudget(byteLimit: byteLimit)
        )
        var cursor: Any?
        while !window.isFinished {
            try Task.checkCancellation()
            let asked = window.nextPageSize
            let response = try await client.execute(QdrantConsoleRequest(
                method: request.method, path: request.path, body: paging.body(limit: asked, cursor: cursor)
            ))
            let points = QdrantPoint.list(fromResponse: response.json) ?? []
            window.absorb(points, asked: asked) { point in
                point.cellBytes(columns: QdrantPoint.columns(of: [point], collection: nil))
            }
            cursor = QdrantScrollPaging.nextCursor(in: response.json)
            if cursor == nil {
                window.finish()
            }
        }
        let points = window.items
        let name = Self.collectionName(in: request.path)
        let known = name.flatMap(rememberedCollection)
        let typed = (known ?? QdrantCollection(name: name ?? "", vectors: [], payloadFields: [])).including(points)
        let result = render(
            points,
            columns: QdrantPoint.columns(of: points, collection: known),
            collection: typed,
            started: started,
            isTruncated: window.reachedByteLimit
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func executeBrowse(
        _ request: QdrantBrowseRequest,
        client: QdrantClient,
        started: Date
    ) async throws -> PluginQueryResult {
        let collection = try await collection(request.collection)
        let filter = try QdrantFilterBuilder.filter(request.filters, logicMode: request.logicMode)
        let points: [QdrantPoint]
        switch try QdrantSortPlan.resolve(request.sorts) {
        case .byID:
            points = try await client.pointPage(
                collection: request.collection, filter: filter, offset: request.offset, limit: request.limit
            )
        case .byPayload(let column, let key, let ascending):
            points = try await client.sortedPage(
                collection: request.collection, filter: filter, column: column, key: key, ascending: ascending,
                offset: request.offset, limit: request.limit, cache: paging
            )
        }
        let typed = collection.including(points, addingKeys: false)
        if typed != collection {
            remember(typed)
        }
        let columns = QdrantSchema.columns(for: typed).map(\.name)
        return render(points, columns: columns, collection: typed, started: started)
    }

    private func executeConsole(
        _ request: QdrantConsoleRequest,
        client: QdrantClient,
        started: Date
    ) async throws -> PluginQueryResult {
        let response = try await client.execute(request)
        if request.kind.tier != .read {
            forgetAfterWrite()
        }
        // An empty point list is a grid with no rows, which is what a save's existence check counts.
        let route = QdrantPathEncoding.segments(of: request.path) ?? []
        if let points = QdrantPoint.list(fromResponse: response.json), !points.isEmpty || route.contains("points") {
            let name = route.count >= 2 && route[0] == "collections" ? Self.collectionName(in: request.path) : nil
            let known = name.flatMap(rememberedCollection)
            // Typed by the points that came back as well, so an export of a fresh query keeps numbers numbers.
            let typed = (known ?? QdrantCollection(name: name ?? "", vectors: [], payloadFields: [])).including(points)
            return render(
                points,
                columns: QdrantPoint.columns(of: points, collection: known),
                collection: typed,
                started: started
            )
        }
        return renderJSON(response, started: started)
    }

    static func collectionName(in path: String) -> String? {
        let segments = path.split(separator: "?").first?.split(separator: "/") ?? []
        guard segments.count >= 2, segments[0] == "collections" else { return nil }
        return String(segments[1]).removingPercentEncoding
    }

    private func render(
        _ points: [QdrantPoint],
        columns: [String],
        collection: QdrantCollection,
        started: Date,
        isTruncated: Bool = false
    ) -> PluginQueryResult {
        let typeNames = columns.map { QdrantSchema.typeName(of: $0, in: collection) }
        return PluginQueryResult(
            columns: columns,
            columnTypeNames: typeNames,
            rows: points.map(cells(columns: columns, typeNames: typeNames)),
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(started),
            isTruncated: isTruncated
        )
    }

    private func cells(columns: [String], typeNames: [String]) -> (QdrantPoint) -> [PluginCellValue] {
        let jsonColumns = Set(zip(columns, typeNames).filter { $0.1 == QdrantFieldType.json.rawValue }.map(\.0))
        return { point in
            point.row(columns: columns, quotingTextIn: jsonColumns).map { $0.map(PluginCellValue.text) ?? .null }
        }
    }

    private func renderJSON(_ response: QdrantHTTPResponse, started: Date) -> PluginQueryResult {
        let text: String
        if let json = response.json, JSONSerialization.isValidJSONObject(json),
           let pretty = try? QdrantJSON.text(json, pretty: true) {
            text = pretty
        } else {
            text = response.text
        }
        return PluginQueryResult(
            columns: ["response"],
            columnTypeNames: ["json"],
            rows: [[.text(text)]],
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(started)
        )
    }

    // MARK: - Export

    // The protocol's default `streamRows` runs `execute` once and buffers the whole collection.
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.makeBounded { continuation, abort in
            let task = Task {
                do {
                    if let name = QdrantOperations.decodeExport(query) {
                        try await self.streamCollection(name, continuation: continuation)
                    } else {
                        let result = try await self.execute(query: query)
                        continuation.yield(.header(PluginStreamHeader(
                            columns: result.columns,
                            columnTypeNames: result.columnTypeNames,
                            estimatedRowCount: nil
                        )))
                        if !result.rows.isEmpty { continuation.yield(.rows(result.rows)) }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { task.cancel() }
        }
    }

    // The grid's columns come from a sample; an export carries every key, so it first reads payloads
    // alone, which skips the vectors that make up most of a page.
    private func streamCollection(
        _ name: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        let client = try requireClient()
        var collection = try await collection(name, refresh: true)
        for try await points in client.pointPages(collection: name, pageSize: Self.exportPageSize, withVector: false) {
            collection = collection.including(points)
        }
        let columns = QdrantSchema.columns(for: collection).map(\.name)
        let typeNames = columns.map { QdrantSchema.typeName(of: $0, in: collection) }
        continuation.yield(.header(PluginStreamHeader(
            columns: columns,
            columnTypeNames: typeNames,
            estimatedRowCount: collection.pointsCount
        )))
        for try await points in client.pointPages(collection: name, pageSize: Self.exportPageSize) {
            _ = await PluginRowStream.deliver(.rows(points.map(cells(columns: columns, typeNames: typeNames))), to: continuation)
        }
    }
}

extension PluginReadBudget: @retroactive QdrantReadBudget {}
