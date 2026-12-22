import Foundation
import TableProFirebaseClient
import TableProFirebaseCore
import TableProPluginKit

extension FirebasePluginDriver {
    static let consolePageSize = 100
    static let exportPageSize = 500
    /// Export fixes its columns from the first page, so a field only later documents have goes here
    /// as JSON rather than being dropped.
    static let extraColumn = "__extra__"

    func execute(query: String) async throws -> PluginQueryResult {
        let started = Date()
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.lowercased() == "select 1" {
            try await ping()
            return PluginQueryResult(columns: ["ok"], columnTypeNames: ["integer"], rows: [[.text("1")]],
                                     rowsAffected: 0, executionTime: elapsed(since: started))
        }
        switch try FirebaseStatement.parse(trimmed) {
        case .browse(let spec):
            return try await browse(spec, started: started)
        case .request(let request):
            switch variant {
            case .firestore:
                return try await executeFirestore(request, started: started)
            case .realtimeDatabase:
                return try await executeRealtimeDatabase(request, started: started)
            }
        }
    }

    // MARK: - Byte-Limited Reads

    static let boundedPageCeiling = 10_000

    // A browse or a query under a byte limit is read a page at a time and stops at the row that crosses it. Any other
    // request is answered in one reply, which is read whole and cut.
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
        if parameters == nil, let statement = try? FirebaseStatement.parse(trimmed),
           let result = try await boundedRead(statement, rowCap: rowCap, byteLimit: byteLimit, started: Date()) {
            return result
        }
        let whole = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        return PluginBoundedStream.trimmed(whole, rowCap: rowCap, byteLimit: byteLimit)
    }

    // Nil for a statement that is read whole.
    private func boundedRead(
        _ statement: FirebaseStatement,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult? {
        switch (statement, variant) {
        case (.browse(let spec), .firestore):
            return try await boundedBrowseFirestore(spec, rowCap: rowCap, byteLimit: byteLimit, started: started)
        case (.browse(let spec), .realtimeDatabase):
            return try await boundedBrowseRealtimeDatabase(spec, rowCap: rowCap, byteLimit: byteLimit, started: started)
        case (.request(let request), .firestore):
            if request.method == .get, let spec = Self.firestoreCollectionSpec(request) {
                return try await boundedBrowseFirestore(spec, rowCap: rowCap, byteLimit: byteLimit, started: started)
            }
            if request.method == .query {
                return try await boundedFirestoreQuery(request, rowCap: rowCap, byteLimit: byteLimit, started: started)
            }
            return nil
        case (.request, .realtimeDatabase):
            return nil
        }
    }

    // Offsets are charged as reads, so a browse in `__name__` order continues from its last document instead.
    private func boundedBrowseFirestore(
        _ spec: FirebaseBrowseSpec,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult {
        let client = try requireFirestore()
        let target = try FirestoreCollectionTarget(table: spec.table)
        if !spec.filters.isEmpty, columnTypes(spec.table).isEmpty {
            _ = try await browseFirestore(FirebaseBrowseSpec(table: spec.table, limit: 20, offset: 0), started: started)
        }
        let types = columnTypes(spec.table)
        let byName = spec.filters.isEmpty && spec.sorts.isEmpty
        let sorts = byName ? [FirebaseSortSpec(column: FirestoreQueryBuilder.nameField, ascending: true)] : spec.sorts
        var window = FirebaseReadWindow<FirestoreDocument, PluginReadBudget>(
            limit: spec.limit > 0 ? spec.limit : nil, rowCap: rowCap, pageCeiling: Self.boundedPageCeiling,
            budget: PluginReadBudget(byteLimit: byteLimit)
        )
        var after: String?
        while !window.isFinished {
            try Task.checkCancellation()
            let asked = window.nextPageSize
            let page = FirebaseBrowseSpec(
                table: spec.table, filters: spec.filters, logicMode: spec.logicMode, sorts: sorts,
                limit: asked, offset: after == nil ? spec.offset + window.items.count : 0
            )
            var body = try FirestoreQueryBuilder.structuredQuery(
                spec: page, target: target, documentRoot: client.documentRoot, typeOf: { types[$0] }
            )
            if let after {
                body = FirestoreQueryBuilder.startingAfter(body, documentPath: after, documentRoot: client.documentRoot)
            }
            let documents = try await client.runQuery(
                parent: target.parentPath, body: body, operation: String(format: String(localized: "read %@"), spec.table)
            )
            window.absorb(documents, asked: asked) { document in document.cellBytes(in: target) }
            if byName {
                after = documents.last?.path ?? after
            }
        }
        let sorted = FirestoreQueryBuilder.sortedFields(spec)
        let notice = sorted.isEmpty ? nil : String(
            format: String(localized: "Sorted by %@. Documents without that field are not shown."),
            sorted.joined(separator: ", ")
        )
        let result = firestoreResult(
            FirestoreRowSet(documents: window.items, target: target), table: spec.table, started: started,
            notice: notice, isTruncated: window.reachedByteLimit
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func boundedFirestoreQuery(
        _ request: FirebaseRequest,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult? {
        guard let body = try? FirebaseJSON.parse(request.body ?? ""), body["structuredQuery"] != nil,
              let paging = FirestoreQueryPaging(body: body)
        else { return nil }
        let client = try requireFirestore()
        // Rows of a query are named by full path, as in a collection group.
        let named = try FirestoreCollectionTarget(table: FirestoreCollectionTarget.groupName("documents"))
        var window = FirebaseReadWindow<FirestoreDocument, PluginReadBudget>(
            limit: paging.limit, rowCap: rowCap, pageCeiling: Self.boundedPageCeiling,
            budget: PluginReadBudget(byteLimit: byteLimit)
        )
        try await window.fill(from: paging.offset, read: { offset, limit in
            try await client.runQuery(
                parent: request.path, body: paging.body(offset: offset, limit: limit), operation: "QUERY"
            )
        }, bytes: { document in document.cellBytes(in: named) })
        let documents = window.items
        let result = firestoreResult(
            FirestoreRowSet(documents: documents, target: try Self.pathTarget(documents)), table: nil, started: started,
            isTruncated: window.reachedByteLimit
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    // Nil for a browse the key cursor cannot page: a filter, or an order by value or by a child.
    private func boundedBrowseRealtimeDatabase(
        _ spec: FirebaseBrowseSpec,
        rowCap: Int?,
        byteLimit: Int,
        started: Date
    ) async throws -> PluginQueryResult? {
        guard spec.filters.isEmpty else { return nil }
        let types = columnTypes(spec.table)
        let plan = try RealtimeDatabaseQueryPlanner.plan(spec: spec, typeOf: { types[$0] })
        guard plan.order == .key, plan.bounds.isEmpty, plan.rawQuery == nil else { return nil }
        let client = try requireRealtimeDatabase()
        let node = Self.nodePath(spec.table)
        var window = FirebaseReadWindow<(key: String, value: FirebaseJSON), PluginReadBudget>(
            limit: spec.limit > 0 ? spec.limit : nil, rowCap: rowCap, pageCeiling: Self.boundedPageCeiling,
            budget: PluginReadBudget(byteLimit: byteLimit)
        )
        var lastKey: String?
        while !window.isFinished {
            try Task.checkCancellation()
            let asked = window.nextPageSize
            let page = RealtimeDatabaseReadPlan.keyPage(
                ascending: plan.ascending, after: lastKey, skipping: spec.offset, count: asked
            )
            let children = try await client.children(node, plan: page)
            window.absorb(children, asked: asked) { child in
                RealtimeDatabaseRowSet.cellBytes(of: child, nodePath: node)
            }
            // A node that holds a plain value answers every page with that value.
            guard let next = children.last?.key, next != lastKey, !next.isEmpty else {
                window.finish()
                continue
            }
            lastKey = next
        }
        let result = databaseResult(
            RealtimeDatabaseRowSet(children: window.items, nodePath: node), table: spec.table, started: started,
            isTruncated: window.reachedByteLimit
        )
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    // MARK: - Browse

    func browse(_ spec: FirebaseBrowseSpec, started: Date = Date()) async throws -> PluginQueryResult {
        switch variant {
        case .firestore:
            return try await browseFirestore(spec, started: started)
        case .realtimeDatabase:
            return try await browseRealtimeDatabase(spec, started: started)
        }
    }

    private func browseFirestore(_ spec: FirebaseBrowseSpec, started: Date) async throws -> PluginQueryResult {
        let client = try requireFirestore()
        let target = try FirestoreCollectionTarget(table: spec.table)
        if !spec.filters.isEmpty, columnTypes(spec.table).isEmpty {
            _ = try await browseFirestore(FirebaseBrowseSpec(table: spec.table, limit: 20, offset: 0), started: started)
        }
        let types = columnTypes(spec.table)
        let body = try FirestoreQueryBuilder.structuredQuery(spec: spec, target: target, documentRoot: client.documentRoot,
                                                             typeOf: { types[$0] })
        let documents = try await client.runQuery(parent: target.parentPath, body: body,
                                                  operation: String(format: String(localized: "read %@"), spec.table))
        let sorted = FirestoreQueryBuilder.sortedFields(spec)
        let notice = sorted.isEmpty ? nil : String(
            format: String(localized: "Sorted by %@. Documents without that field are not shown."),
            sorted.joined(separator: ", ")
        )
        return firestoreResult(FirestoreRowSet(documents: documents, target: target), table: spec.table, started: started, notice: notice)
    }

    func firestoreResult(
        _ rows: FirestoreRowSet,
        table: String?,
        started: Date,
        notice: String? = nil,
        isTruncated: Bool = false
    ) -> PluginQueryResult {
        if let table {
            rememberColumnTypes(table, columns: rows.columns, types: rows.columnTypes)
        }
        rememberCellTypes(rows.cellTypes)
        var result = PluginQueryResult(
            columns: rows.columns,
            columnTypeNames: rows.columnTypes,
            rows: rows.rows.map { $0.map(Self.cell) },
            rowsAffected: 0,
            executionTime: elapsed(since: started),
            isTruncated: isTruncated,
            statusMessage: notice
        )
        result.rowLocators = rows.locators
        result.absentCells = rows.absentCells
        return result
    }

    private func browseRealtimeDatabase(_ spec: FirebaseBrowseSpec, started: Date) async throws -> PluginQueryResult {
        let client = try requireRealtimeDatabase()
        if !spec.filters.isEmpty, columnTypes(spec.table).isEmpty {
            _ = try await browseRealtimeDatabase(FirebaseBrowseSpec(table: spec.table, limit: 20, offset: 0), started: started)
        }
        let types = columnTypes(spec.table)
        let plan = try RealtimeDatabaseQueryPlanner.plan(spec: spec, typeOf: { types[$0] })
        let node = Self.nodePath(spec.table)
        let children = try await client.children(node, plan: plan)
        return databaseResult(RealtimeDatabaseRowSet(children: children, nodePath: node), table: spec.table, started: started)
    }

    func databaseResult(
        _ rows: RealtimeDatabaseRowSet,
        table: String?,
        started: Date,
        isTruncated: Bool = false
    ) -> PluginQueryResult {
        if let table {
            rememberColumnTypes(table, columns: rows.columns, types: rows.columnTypes)
        }
        rememberCellTypes(rows.cellTypes)
        var result = PluginQueryResult(
            columns: rows.columns,
            columnTypeNames: rows.columnTypes,
            rows: rows.rows.map { $0.map(PluginCellValue.fromOptional) },
            rowsAffected: 0,
            executionTime: elapsed(since: started),
            isTruncated: isTruncated
        )
        result.rowLocators = rows.locators
        result.absentCells = rows.absentCells
        return result
    }

    static func cell(_ display: FirestoreCell.Display) -> PluginCellValue {
        switch display {
        case .null: return .null
        case .text(let text): return .text(text)
        case .bytes(let data): return .bytes(data)
        }
    }

    // MARK: - Console: Firestore

    private func executeFirestore(_ request: FirebaseRequest, started: Date) async throws -> PluginQueryResult {
        let client = try requireFirestore()
        switch request.method {
        case .get:
            return try await firestoreGet(request, client: client, started: started)
        case .query:
            let body = try FirebaseJSON.parse(request.body ?? "")
            guard body["structuredQuery"] != nil else {
                throw FirebaseError.configuration(String(localized: "QUERY needs a JSON body with a structuredQuery."))
            }
            let documents = try await client.runQuery(parent: request.path, body: body, operation: "QUERY")
            return firestoreResult(FirestoreRowSet(documents: documents, target: try Self.pathTarget(documents)), table: nil, started: started)
        case .post:
            let fields = try FirestoreDocumentJSON.fields(from: request.body ?? "")
            let created = try await client.createDocument(collectionPath: request.path, documentId: request.queryValue("documentId"), fields: fields)
            return writeResult(created.path, started: started)
        case .patch:
            guard FirestorePath.isDocument(request.path) else {
                throw FirebaseError.configuration(String(localized: "PATCH needs a document path, such as users/alice."))
            }
            let fields = try FirestoreDocumentJSON.fields(from: request.body ?? "")
            let mask = request.queryValue("updateMask").map(FirestoreQueryBuilder.maskFields)
            try await client.patchDocument(request.path, fields: fields, mask: mask)
            return writeResult(request.path, started: started)
        case .delete:
            guard FirestorePath.isDocument(request.path) else {
                throw FirebaseError.configuration(String(localized: "DELETE needs a document path, such as users/alice."))
            }
            try await client.deleteDocument(request.path)
            return writeResult(request.path, started: started)
        case .put:
            throw FirebaseError.unsupported(String(localized: "Firestore has no PUT. Use POST to create a document and PATCH to change one."))
        }
    }

    private func firestoreGet(_ request: FirebaseRequest, client: FirestoreClient, started: Date) async throws -> PluginQueryResult {
        let listsCollections = request.path.isEmpty
            || (FirestorePath.isDocument(request.path) && request.queryValue("collections") != nil)
        if listsCollections {
            let ids = try await client.listCollectionIds(parent: request.path)
            return PluginQueryResult(columns: ["collection"], columnTypeNames: ["string"], rows: ids.map { [.text($0)] },
                                     rowsAffected: 0, executionTime: elapsed(since: started))
        }
        guard let spec = Self.firestoreCollectionSpec(request) else {
            guard let document = try await client.getDocument(request.path) else {
                throw FirebaseError.notFound(String(format: String(localized: "No document at %@."), request.path))
            }
            let target = try FirestoreCollectionTarget(table: FirestorePath.split(collectionPath: request.path).parent)
            return firestoreResult(FirestoreRowSet(documents: [document], target: target), table: nil, started: started)
        }
        return try await browseFirestore(spec, started: started)
    }

    // A GET of a collection reads it as a browse; nil for a GET of a document or of a list of collections.
    static func firestoreCollectionSpec(_ request: FirebaseRequest) -> FirebaseBrowseSpec? {
        guard !request.path.isEmpty, !FirestorePath.isDocument(request.path) else { return nil }
        let limit = request.queryValue("pageSize").flatMap(Int.init) ?? consolePageSize
        return FirebaseBrowseSpec(table: request.path, limit: limit, offset: 0)
    }

    /// A console query can span parents, so its rows are named by full path.
    private static func pathTarget(_ documents: [FirestoreDocument]) throws -> FirestoreCollectionTarget {
        let id = documents.first.map { FirestorePath.split(collectionPath: FirestorePath.split(collectionPath: $0.path).parent).collectionId }
        return try FirestoreCollectionTarget(table: FirestoreCollectionTarget.groupName(id ?? "documents"))
    }

    // MARK: - Console: Realtime Database

    private func executeRealtimeDatabase(_ request: FirebaseRequest, started: Date) async throws -> PluginQueryResult {
        try Self.refuseWholeDatabaseWrite(request)
        let client = try requireRealtimeDatabase()
        switch request.method {
        case .get:
            let json = try await client.get(request.path, query: request.query)
            if case .object(let members) = json {
                let children = members.map { (key: $0.key, value: $0.value) }
                    .sorted { RealtimeDatabaseOrdering.keyPrecedes($0.key, $1.key) }
                return databaseResult(RealtimeDatabaseRowSet(children: children, nodePath: request.path), table: nil, started: started)
            }
            return databaseResult(RealtimeDatabaseRowSet(children: json == .null ? [] : [("", json)], nodePath: request.path),
                                  table: nil, started: started)
        case .put:
            try await client.put(request.path, value: try FirebaseJSON.parse(request.body ?? ""))
            return writeResult("/" + request.path, started: started)
        case .patch:
            guard case .object(let values) = try FirebaseJSON.parse(request.body ?? "") else {
                throw FirebaseError.configuration(String(localized: "PATCH needs a JSON object of the children to change."))
            }
            try await client.patch(request.path, values: values)
            return writeResult("/" + request.path, started: started)
        case .post:
            let key = try await client.push(request.path, value: try FirebaseJSON.parse(request.body ?? ""))
            return writeResult(RealtimeDatabasePath.join("/" + request.path, key ?? ""), started: started)
        case .delete:
            try await client.delete(request.path)
            return writeResult("/" + request.path, started: started)
        case .query:
            throw FirebaseError.unsupported(String(localized: "QUERY is for Firestore. Use GET with orderBy, equalTo, startAt or limitToFirst."))
        }
    }

    /// `PUT /` replaces every node, so it is refused like `DELETE /`.
    static func refuseWholeDatabaseWrite(_ request: FirebaseRequest) throws {
        guard request.path.isEmpty else { return }
        switch request.method {
        case .delete:
            throw FirebaseError.unsupported(String(localized: "Deleting the whole database is not offered. Delete its children one at a time."))
        case .put:
            throw FirebaseError.unsupported(String(localized: "Replacing the whole database is not offered. Write its children one at a time."))
        case .get, .query, .patch, .post:
            return
        }
    }

    private func writeResult(_ path: String, started: Date) -> PluginQueryResult {
        PluginQueryResult(columns: ["path"], columnTypeNames: ["string"], rows: [[.text(path)]],
                          rowsAffected: 1, executionTime: elapsed(since: started))
    }

    // MARK: - Export

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.makeBounded { continuation, abort in
            let task = Task {
                do {
                    if case .browse(let spec)? = try? FirebaseStatement.parse(query), spec.limit == 0 {
                        try await self.export(spec, continuation: continuation)
                    } else {
                        let result = try await self.execute(query: query)
                        continuation.yield(.header(PluginStreamHeader(columns: result.columns, columnTypeNames: result.columnTypeNames,
                                                                      estimatedRowCount: nil)))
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

    private func export(_ spec: FirebaseBrowseSpec, continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation) async throws {
        var header: [String]?
        var types: [String] = []
        try await forEachExportPage(spec) { columns, columnTypes, rows in
            if header == nil {
                header = columns + [Self.extraColumn]
                types = columnTypes + ["map"]
                continuation.yield(.header(PluginStreamHeader(columns: header ?? [], columnTypeNames: types, estimatedRowCount: nil)))
            }
            let fixed = header ?? []
            _ = await PluginRowStream.deliver(.rows(rows.map { row in Self.align(row, columns: columns, to: fixed) }), to: continuation)
        }
        if header == nil {
            continuation.yield(.header(PluginStreamHeader(columns: [Self.extraColumn], columnTypeNames: ["map"], estimatedRowCount: nil)))
        }
    }

    static func align(_ row: [PluginCellValue], columns: [String], to header: [String]) -> [PluginCellValue] {
        var byName: [String: PluginCellValue] = [:]
        for (column, value) in zip(columns, row) { byName[column] = value }
        var aligned = header.dropLast().map { byName.removeValue(forKey: $0) ?? .null }
        let extra = byName.filter { !$0.value.isNull }.mapValues { FirebaseJSON.string($0.asText ?? $0.sortKey) }
        aligned.append(extra.isEmpty ? .null : .text(FirebaseJSON.object(extra).text()))
        return aligned
    }

    private func forEachExportPage(
        _ spec: FirebaseBrowseSpec,
        page: ([String], [String], [[PluginCellValue]]) async throws -> Void
    ) async throws {
        switch variant {
        case .firestore:
            let client = try requireFirestore()
            let target = try FirestoreCollectionTarget(table: spec.table)
            let types = columnTypes(spec.table)
            var cursor: String?
            repeat {
                try Task.checkCancellation()
                let pageSpec = FirebaseBrowseSpec(table: spec.table, filters: spec.filters, logicMode: spec.logicMode,
                                                  sorts: [FirebaseSortSpec(column: FirestoreQueryBuilder.nameField, ascending: true)],
                                                  limit: Self.exportPageSize, offset: 0)
                var body = try FirestoreQueryBuilder.structuredQuery(spec: pageSpec, target: target, documentRoot: client.documentRoot,
                                                                     typeOf: { types[$0] })
                if let cursor {
                    body = FirestoreQueryBuilder.startingAfter(body, documentPath: cursor, documentRoot: client.documentRoot)
                }
                let documents = try await client.runQuery(parent: target.parentPath, body: body,
                                                          operation: String(format: String(localized: "export %@"), spec.table))
                guard !documents.isEmpty else { return }
                let rows = FirestoreRowSet(documents: documents, target: target)
                try await page(rows.columns, rows.columnTypes, rows.rows.map { $0.map(Self.cell) })
                cursor = documents.count == Self.exportPageSize ? documents.last?.path : nil
            } while cursor != nil
        case .realtimeDatabase:
            guard spec.filters.isEmpty else {
                let result = try await browse(spec)
                try await page(result.columns, result.columnTypeNames, result.rows)
                return
            }
            let client = try requireRealtimeDatabase()
            let node = Self.nodePath(spec.table)
            var lastKey: String?
            repeat {
                try Task.checkCancellation()
                var bounds: [String: String] = [:]
                if let lastKey { bounds["startAfter"] = FirebaseJSON.string(lastKey).text() }
                let plan = RealtimeDatabaseReadPlan(order: .key, ascending: true, bounds: bounds,
                                                    fetchCount: Self.exportPageSize, dropCount: 0)
                let children = try await client.children(node, plan: plan)
                guard !children.isEmpty else { return }
                let rows = RealtimeDatabaseRowSet(children: children, nodePath: node)
                try await page(rows.columns, rows.columnTypes, rows.rows.map { $0.map(PluginCellValue.fromOptional) })
                lastKey = children.count == Self.exportPageSize ? children.last?.key : nil
            } while lastKey != nil
        }
    }
}

extension PluginReadBudget: @retroactive FirebaseReadBudget {}
