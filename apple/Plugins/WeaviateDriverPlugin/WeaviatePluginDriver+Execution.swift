import Foundation
import TableProPluginKit
import TableProWeaviateClient
import TableProWeaviateCore

extension WeaviatePluginDriver {
    func execute(query: String) async throws -> PluginQueryResult {
        let started = Date()
        let client = try requireClient()
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)

        if trimmed.lowercased() == "select 1" {
            try await client.ping()
            return PluginQueryResult(
                columns: ["ok"],
                columnTypeNames: ["int"],
                rows: [[.text("1")]],
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(started)
            )
        }

        if WeaviateBrowseQuery.isTagged(trimmed) {
            return try await executeSearch(trimmed, client: client, started: started)
        }
        if WeaviateWriteCodec.isTagged(trimmed) {
            return try await executeWrite(trimmed, client: client, started: started)
        }
        if let console = WeaviateConsoleParser.parse(trimmed) {
            return try await executeConsole(console, client: client, started: started)
        }
        if WeaviateGraphQL.looksLikeGraphQL(trimmed) {
            return try await executeGraphQL(trimmed, client: client, started: started)
        }

        throw WeaviateError.malformedResponse(
            String(localized: "Enter a GraphQL query, or a request like GET /v1/schema.")
        )
    }

    // MARK: - Export

    static let exportPageSize = 500

    // An export walks the collection a page at a time instead of holding it whole. The protocol default runs
    // `execute` once and buffers everything, fine for a grid page and not for an export.
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let collectionName = WeaviateOperations.decodeExport(query) else {
            return defaultStreamRows(query: query)
        }
        return PluginRowStream.makeBounded { continuation, abort in
            let task = Task {
                do {
                    try await self.streamCollection(collectionName, continuation: continuation)
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { task.cancel() }
        }
    }

    private func streamCollection(
        _ name: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        let client = try requireClient()
        let collection = try await cachedCollection(name)
        let columns = WeaviateSchema.columns(for: collection).map(\.name)
        continuation.yield(.header(PluginStreamHeader(
            columns: columns,
            columnTypeNames: columns.map { typeName(for: $0, collection: collection) },
            estimatedRowCount: nil
        )))

        for try await objects in client.objectPages(collection: name, pageSize: Self.exportPageSize) {
            let rows: [PluginRow] = objects.map { object in
                WeaviateObjectCodec.row(for: object, columns: columns).map { value in
                    value.map(PluginCellValue.text) ?? .null
                }
            }
            _ = await PluginRowStream.deliver(.rows(rows), to: continuation)
        }
    }

    private func defaultStreamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream(bufferingPolicy: .unbounded) { continuation in
            let task = Task {
                do {
                    let result = try await self.execute(query: query)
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

    private func executeSearch(
        _ query: String,
        client: WeaviateClient,
        started: Date
    ) async throws -> PluginQueryResult {
        guard let parsed = WeaviateBrowseQuery.parse(query) else {
            throw WeaviateError.malformedResponse(String(localized: "Invalid browse request."))
        }
        let collection = try await cachedCollection(parsed.collection)
        let objects = try await browseObjects(
            parsed, collection: collection, limit: parsed.limit, offset: parsed.offset, client: client
        )
        return render(objects: objects, collection: collection, columns: parsed.propertyNames, started: started)
    }

    private func browseObjects(
        _ parsed: WeaviateParsedSearch,
        collection: WeaviateCollection,
        limit: Int,
        offset: Int,
        client: WeaviateClient
    ) async throws -> [WeaviateObject] {
        let wantsVector = parsed.propertyNames.isEmpty
            || parsed.propertyNames.contains(WeaviateSchema.vectorColumn)
        if parsed.usesGraphQL {
            let graphql = try WeaviateGraphQL.getQuery(
                collection: parsed.collection,
                properties: parsed.propertyNames,
                limit: limit,
                offset: offset,
                sorts: parsed.sortableSorts,
                filters: parsed.filters,
                logicMode: parsed.logicMode,
                schema: propertySchema(of: collection),
                includeVector: wantsVector
            )
            let response = try await client.graphql(graphql)
            return WeaviateObjectCodec.objects(fromGraphQL: response.json as Any)
        }
        return try await client.objects(
            collection: parsed.collection,
            limit: limit,
            offset: offset,
            includeVector: wantsVector
        )
    }

    // MARK: - Byte-Limited Reads

    // A browse or an object list under a byte limit asks for its leading objects, and again for more while they fall
    // short of the limit, and keeps the object that crosses it. A GraphQL query is the user's own text, so it is read
    // whole and cut, as is any other request.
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
            if WeaviateBrowseQuery.isTagged(trimmed), let parsed = WeaviateBrowseQuery.parse(trimmed) {
                return try await boundedBrowse(
                    parsed, client: client, rowCap: rowCap, byteLimit: byteLimit, started: started
                )
            }
            if !WeaviateWriteCodec.isTagged(trimmed),
               let request = WeaviateConsoleParser.parse(trimmed),
               let paging = WeaviateObjectListPaging(method: request.method, path: request.path) {
                return try await boundedObjectList(
                    paging, client: client, rowCap: rowCap, byteLimit: byteLimit, started: started
                )
            }
        }
        let whole = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        return PluginBoundedStream.trimmed(whole, rowCap: rowCap, byteLimit: byteLimit)
    }

    // Reads separated by a write or a tie in the sort can each order objects their own way, so every run asks again
    // from the browse's own offset and only the last run is kept. The browse names its columns, so every run renders
    // against the same ones.
    private func boundedBrowse(
        _ parsed: WeaviateParsedSearch,
        client: WeaviateClient,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult {
        let collection = try await cachedCollection(parsed.collection)
        var asked: Int?
        var lastRun = PluginQueryResult.empty
        return try await PluginBoundedStream.collectRerunning(rowCap: rowCap, byteLimit: byteLimit) { limit in
            let wanted = min(limit, parsed.limit)
            // A run that already asked for the browse's whole limit is the answer; asking again would only repeat it.
            if wanted == asked { return lastRun }
            asked = wanted
            var objects: [WeaviateObject] = []
            if wanted > 0 {
                objects = try await browseObjects(
                    parsed, collection: collection, limit: wanted, offset: parsed.offset, client: client
                )
            }
            lastRun = render(objects: objects, collection: collection, columns: parsed.propertyNames, started: started)
            return lastRun
        }
    }

    // A list by offset is run again from its own offset, as a browse is. One by `after` pages past the last object's
    // id, an order the server keeps from one request to the next.
    private func boundedObjectList(
        _ paging: WeaviateObjectListPaging,
        client: WeaviateClient,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult {
        guard !paging.continuesAfter else {
            return try await boundedObjectListAfter(
                paging, client: client, rowCap: rowCap, byteLimit: byteLimit, started: started
            )
        }
        var objects: [WeaviateObject] = []
        var last: WeaviateHTTPResponse?
        var asked: Int?
        var lastRun = PluginQueryResult.empty
        let kept = try await PluginBoundedStream.collectRerunning(rowCap: rowCap, byteLimit: byteLimit) { limit in
            let wanted = min(limit, paging.limit)
            // A run that already asked for the list's whole limit is the answer; asking again would only repeat it.
            if wanted == asked { return lastRun }
            asked = wanted
            let path = paging.path(offset: paging.offset, limit: wanted, after: nil)
            let response = try await client.execute(console: WeaviateConsoleRequest(method: "GET", path: path, body: nil))
            last = response
            objects = response.json.map { WeaviateObject.parseList($0) } ?? []
            if objects.isEmpty {
                lastRun = .empty
            } else {
                lastRun = await renderReturnedColumns(objects, started: started)
            }
            return lastRun
        }
        let shown = Array(objects.prefix(kept.rows.count))
        if shown.isEmpty, let last {
            return PluginBoundedStream.trimmed(renderJSON(last, started: started), rowCap: rowCap, byteLimit: byteLimit)
        }
        return await renderReturnedColumns(shown, started: started, isTruncated: kept.isTruncated)
    }

    private func boundedObjectListAfter(
        _ paging: WeaviateObjectListPaging,
        client: WeaviateClient,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult {
        var window = WeaviateReadWindow<WeaviateObject, PluginReadBudget>(
            limit: paging.limit, rowCap: rowCap, pageCeiling: Self.boundedPageCeiling,
            budget: PluginReadBudget(byteLimit: byteLimit)
        )
        var after: String?
        var last: WeaviateHTTPResponse?
        while !window.isFinished {
            try Task.checkCancellation()
            let asked = window.nextPageSize
            let path = paging.path(offset: paging.offset, limit: asked, after: after)
            let response = try await client.execute(console: WeaviateConsoleRequest(method: "GET", path: path, body: nil))
            last = response
            let objects = response.json.map { WeaviateObject.parseList($0) } ?? []
            window.absorb(objects, asked: asked) { object in
                Self.objectBytes(object, columns: returnedColumns(of: [object], collection: Self.noCollection))
            }
            after = objects.last?.uuid
            if after?.isEmpty ?? true { window.finish() }
        }
        if window.items.isEmpty, let last {
            return PluginBoundedStream.trimmed(renderJSON(last, started: started), rowCap: rowCap, byteLimit: byteLimit)
        }
        let result = await renderReturnedColumns(window.items, started: started, isTruncated: window.reachedByteLimit)
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    static let boundedPageCeiling = 10_000
    private static let noCollection = WeaviateCollection(name: "", properties: [])

    // The cells the grid shows for the object, as `PluginReadBudget` counts them.
    private static func objectBytes(_ object: WeaviateObject, columns: [String]) -> Int {
        WeaviateObjectCodec.row(for: object, columns: columns).reduce(0) { total, cell in
            total + (cell?.utf8.count ?? 0)
        }
    }

    private func executeWrite(
        _ statement: String,
        client: WeaviateClient,
        started: Date
    ) async throws -> PluginQueryResult {
        guard let request = WeaviateWriteCodec.decode(statement) else {
            throw WeaviateError.malformedResponse(String(localized: "Invalid write request."))
        }
        let response = try await client.execute(write: request)
        let outcome: String
        if let json = WeaviateJSON.dictionary(response.json), let id = json["id"] as? String {
            outcome = id
        } else if response.statusCode == 204 {
            outcome = "deleted"
        } else {
            outcome = "ok"
        }
        return PluginQueryResult(
            columns: ["result"],
            columnTypeNames: ["text"],
            rows: [[.text(outcome)]],
            rowsAffected: 1,
            executionTime: Date().timeIntervalSince(started)
        )
    }

    private func executeConsole(
        _ request: WeaviateConsoleRequest,
        client: WeaviateClient,
        started: Date
    ) async throws -> PluginQueryResult {
        if request.method == "POST", request.path.hasPrefix("/v1/graphql"), let body = request.body {
            return try await executeGraphQL(body, client: client, started: started)
        }
        let response = try await client.execute(console: request)
        if request.path.hasPrefix("/v1/objects"), let json = response.json {
            let objects = WeaviateObject.parseList(json)
            if !objects.isEmpty {
                return await renderReturnedColumns(objects, started: started)
            }
        }
        return renderJSON(response, started: started)
    }

    private func executeGraphQL(
        _ query: String,
        client: WeaviateClient,
        started: Date
    ) async throws -> PluginQueryResult {
        let response = try await client.graphql(query)
        let objects = WeaviateObjectCodec.objects(fromGraphQL: response.json as Any)
        if !objects.isEmpty {
            return await renderReturnedColumns(objects, started: started)
        }
        return renderJSON(response, started: started)
    }

    /// A console query selects its own fields, so the result shows what came back rather than every
    /// column the collection has. That is also what carries `_additional { distance }` into the grid.
    private func renderReturnedColumns(
        _ objects: [WeaviateObject],
        started: Date,
        isTruncated: Bool = false
    ) async -> PluginQueryResult {
        let collectionName = objects.first?.className ?? ""
        let collection = (try? await cachedCollection(collectionName))
            ?? WeaviateCollection(name: collectionName, properties: [])
        return render(
            objects: objects,
            collection: collection,
            columns: returnedColumns(of: objects, collection: collection),
            started: started,
            isTruncated: isTruncated
        )
    }

    private func returnedColumns(of objects: [WeaviateObject], collection: WeaviateCollection) -> [String] {
        let declared = collection.properties.map(\.name)
        let returned = Set(objects.flatMap { $0.properties.keys })
        var columns: [String] = []
        if objects.contains(where: { !$0.uuid.isEmpty }) {
            columns.append(WeaviateSchema.uuidColumn)
        }
        columns += declared.filter { returned.contains($0) }
        columns += returned.subtracting(declared).sorted()
        if objects.contains(where: { $0.vector != nil }) {
            columns.append(WeaviateSchema.vectorColumn)
        }
        return columns.isEmpty ? [WeaviateSchema.uuidColumn] : columns
    }

    private func render(
        objects: [WeaviateObject],
        collection: WeaviateCollection,
        columns: [String],
        started: Date,
        isTruncated: Bool = false
    ) -> PluginQueryResult {
        let resolved = columns.isEmpty
            ? WeaviateSchema.columns(for: collection).map(\.name)
            : columns
        let rows = objects.map { object in
            WeaviateObjectCodec.row(for: object, columns: resolved).map { value in
                value.map(PluginCellValue.text) ?? .null
            }
        }
        return PluginQueryResult(
            columns: resolved,
            columnTypeNames: resolved.map { typeName(for: $0, collection: collection) },
            rows: rows,
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(started),
            isTruncated: isTruncated
        )
    }

    private func renderJSON(_ response: WeaviateHTTPResponse, started: Date) -> PluginQueryResult {
        let pretty: String
        if let json = response.json, JSONSerialization.isValidJSONObject(json),
           let text = try? WeaviateJSON.text(json, pretty: true) {
            pretty = text
        } else {
            pretty = response.text
        }
        return PluginQueryResult(
            columns: ["response"],
            columnTypeNames: ["json"],
            rows: [[.text(pretty)]],
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(started)
        )
    }
}

extension PluginReadBudget: @retroactive WeaviateReadBudget {}
