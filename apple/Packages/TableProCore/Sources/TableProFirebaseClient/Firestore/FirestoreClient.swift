import Foundation
import TableProFirebaseCore
import TableProGoogleCloud
import TableProWireIO

public final class FirestoreClient: @unchecked Sendable {
    public let projectId: String
    private let baseURL: URL
    private let requester: GoogleRESTRequester
    private let lock = NSLock()
    private var database: String

    public init(
        projectId: String,
        database: String,
        baseURL: URL,
        transport: any GoogleRESTTransport,
        credential: GoogleRESTCredential,
        timeout: @escaping @Sendable () -> TimeInterval
    ) {
        self.projectId = projectId
        self.database = database
        self.baseURL = baseURL
        self.requester = GoogleRESTRequester(transport: transport, credential: credential, timeout: timeout)
    }

    public var currentDatabase: String {
        lock.withLock { database }
    }

    public func switchDatabase(to name: String) {
        lock.withLock { database = name }
    }

    public var documentRoot: String {
        "projects/\(projectId)/databases/\(currentDatabase)/documents"
    }

    // MARK: - Catalog

    /// Native-mode databases only: a Datastore-mode database answers every Firestore call with an
    /// error.
    public func listDatabases() async throws -> [String] {
        let response = try await requester.send(method: "GET", url: try url("projects/\(projectId)/databases"))
        try response.requireSuccess(String(localized: "list databases"))
        let databases = try response.json()["databases"]?.arrayValue ?? []
        return databases.compactMap { database -> String? in
            guard let name = database["name"]?.stringValue else { return nil }
            let type = database["type"]?.stringValue ?? "FIRESTORE_NATIVE"
            return type == "FIRESTORE_NATIVE" ? FirestorePath.lastSegment(name) : nil
        }.sorted()
    }

    public func listCollectionIds(parent: String, limit: Int = 1_000) async throws -> [String] {
        var ids: [String] = []
        var pageToken: String?
        repeat {
            var body: [String: FirebaseJSON] = ["pageSize": .int(Int64(min(limit, 300)))]
            if let pageToken { body["pageToken"] = .string(pageToken) }
            let response = try await requester.send(
                method: "POST",
                url: try url(documentName(parent) + ":listCollectionIds"),
                body: FirebaseJSON.object(body).data()
            )
            try response.requireSuccess(String(format: String(localized: "list the collections of %@"), parent.isEmpty ? "/" : parent))
            let json = try response.json()
            ids += (json["collectionIds"]?.arrayValue ?? []).compactMap(\.stringValue)
            pageToken = json["nextPageToken"]?.stringValue
        } while pageToken != nil && ids.count < limit
        return ids
    }

    // MARK: - Reads

    public func runQuery(parent: String, body: FirebaseJSON, operation: String) async throws -> [FirestoreDocument] {
        try await runQuery(parent: parent, body: body, operation: operation, limit: nil).documents
    }

    // The leading documents of the same query, and whether the reply held more.
    public func runQuery(
        parent: String,
        body: FirebaseJSON,
        operation: String,
        limit: JSONReplyLimit?
    ) async throws -> (documents: [FirestoreDocument], isCut: Bool) {
        let response = try await requester.send(
            method: "POST",
            url: try url(documentName(parent) + ":runQuery"),
            body: body.data(),
            limit: limit
        )
        try response.requireSuccess(operation)
        let root = documentRoot
        let documents = try (response.json().arrayValue ?? []).compactMap { item in
            // The query streams its results, so one that fails partway has already answered 200 and says so here.
            if let error = item["error"] {
                var status = 500
                if case .int(let code)? = error["code"] { status = Int(code) }
                throw FirebaseError.from(status: status, body: item.data(), operation: operation)
            }
            return try FirestoreDocument(queryResult: item, documentRoot: root)
        }
        return (documents, response.isCut)
    }

    // For `runQuery`, whose reply is an array of one result per document. `target` decides the name cell a row shows.
    public func queryLimit(
        rowCap: Int?,
        byteLimit: Int,
        target: FirestoreCollectionTarget
    ) -> JSONReplyLimit {
        let root = documentRoot
        return JSONReplyLimit(rowArrays: [[]], rowCap: rowCap, byteLimit: byteLimit) { item in
            guard let json = try? FirebaseJSON.parse(item),
                  let document = try? FirestoreDocument(queryResult: json, documentRoot: root)
            else { return nil }
            return document.cellBytes(in: target)
        }
    }

    public func count(parent: String, body: FirebaseJSON, operation: String) async throws -> Int? {
        let response = try await requester.send(
            method: "POST",
            url: try url(documentName(parent) + ":runAggregationQuery"),
            body: body.data()
        )
        try response.requireSuccess(operation)
        for item in try response.json().arrayValue ?? [] {
            if let total = item["result"]?["aggregateFields"]?["total"]?["integerValue"] {
                switch total {
                case .string(let text): return Int(text)
                case .int(let value): return Int(value)
                default: return nil
                }
            }
        }
        return nil
    }

    public func getDocument(_ path: String) async throws -> FirestoreDocument? {
        let response = try await requester.send(method: "GET", url: try url(documentName(path)))
        if response.statusCode == 404 { return nil }
        try response.requireSuccess(String(format: String(localized: "read %@"), path))
        return try FirestoreDocument(rest: response.json(), documentRoot: documentRoot)
    }

    // MARK: - Writes

    public func createDocument(
        collectionPath: String,
        documentId: String?,
        fields: [String: FirestoreValue]
    ) async throws -> FirestoreDocument {
        let split = FirestorePath.split(collectionPath: collectionPath)
        var query: [URLQueryItem] = []
        if let documentId, !documentId.isEmpty {
            query.append(URLQueryItem(name: "documentId", value: documentId))
        }
        let root = documentRoot
        let response = try await requester.send(
            method: "POST",
            url: try url(documentName(split.parent) + "/" + Self.encodedPathSegment(split.collectionId), query: query),
            body: FirebaseJSON.object(["fields": .object(fields.mapValues { $0.rest(documentRoot: root) })]).data()
        )
        try response.requireSuccess(String(format: String(localized: "create a document in %@"), collectionPath))
        return try FirestoreDocument(rest: response.json(), documentRoot: root)
    }

    /// A masked field missing from `fields` is removed; without a mask the whole document is
    /// replaced.
    public func patchDocument(
        _ path: String,
        fields: [String: FirestoreValue],
        mask: [String]?,
        updateTime: String? = nil,
        mustExist: Bool = true
    ) async throws {
        var query = (mask ?? []).map { URLQueryItem(name: "updateMask.fieldPaths", value: FirestoreQueryBuilder.fieldPath($0)) }
        if let updateTime {
            query.append(URLQueryItem(name: "currentDocument.updateTime", value: updateTime))
        } else if mustExist {
            query.append(URLQueryItem(name: "currentDocument.exists", value: "true"))
        }
        let root = documentRoot
        let response = try await requester.send(
            method: "PATCH",
            url: try url(documentName(path), query: query),
            body: FirebaseJSON.object(["fields": .object(fields.mapValues { $0.rest(documentRoot: root) })]).data()
        )
        try response.requireSuccess(String(format: String(localized: "write %@"), path))
    }

    public func deleteDocument(_ path: String) async throws {
        let response = try await requester.send(method: "DELETE", url: try url(documentName(path)))
        try response.requireSuccess(String(format: String(localized: "delete %@"), path))
    }

    public func ping() async throws {
        _ = try await listCollectionIds(parent: "", limit: 1)
    }

    // MARK: - URLs

    func documentName(_ path: String) -> String {
        let segments = FirebaseScalars.split(path, separator: "/").map(Self.encodedPathSegment)
        let root = "projects/\(Self.encodedSegment(projectId))/databases/\(Self.encodedSegment(currentDatabase))/documents"
        return segments.isEmpty ? root : root + "/" + segments.joined(separator: "/")
    }

    func url(_ path: String, query: [URLQueryItem] = []) throws -> URL {
        guard var components = URLComponents(string: baseURL.absoluteString + path) else {
            throw FirebaseError.configuration(String(format: String(localized: "“%@” is not a valid path."), path))
        }
        components.percentEncodedQuery = FirebaseQueryString.encode(query)
        guard let url = components.url else {
            throw FirebaseError.configuration(String(format: String(localized: "“%@” is not a valid path."), path))
        }
        return url
    }

    /// A domain-scoped project ID such as `example.com:shop` keeps its `:`.
    static func encodedSegment(_ segment: String) -> String {
        var allowed = CharacterSet.urlPathAllowed
        allowed.remove(charactersIn: "/?#")
        return segment.addingPercentEncoding(withAllowedCharacters: allowed) ?? segment
    }

    /// A `:` left raw in the last segment reads as a custom method, so `users/uid:1` would call
    /// method `1` on `users/uid`.
    static func encodedPathSegment(_ segment: String) -> String {
        encodedSegment(segment).replacingOccurrences(of: ":", with: "%3A")
    }
}
