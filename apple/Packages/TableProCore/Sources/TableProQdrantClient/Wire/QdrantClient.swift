import Foundation
import TableProQdrantCore
import TableProWireIO

public struct QdrantScrollPage: @unchecked Sendable {
    public let points: [QdrantPoint]
    // Nil once the collection is exhausted.
    public let nextCursor: Any?
    var limited: QdrantLimitedRead?
}

// The leading points of a page, and what a read under a limit still allows after them.
public struct QdrantPointPage: Sendable {
    public let points: [QdrantPoint]
    public let isCut: Bool
    let limitLeft: JSONReplyLimit?

    init(points: [QdrantPoint], limited: QdrantLimitedRead?, limit: JSONReplyLimit?) {
        self.points = points
        isCut = limited?.isCut ?? false
        limitLeft = limited.map { limit?.less(rows: $0.rows, bytes: $0.bytes) } ?? limit
    }

    private init(points: [QdrantPoint], isCut: Bool, limitLeft: JSONReplyLimit?) {
        self.points = points
        self.isCut = isCut
        self.limitLeft = limitLeft
    }

    func followed(by next: QdrantPointPage) -> QdrantPointPage {
        QdrantPointPage(points: points + next.points, isCut: next.isCut, limitLeft: next.limitLeft)
    }
}

public final class QdrantClient: @unchecked Sendable {
    public static let sampleSize = 100

    public let settings: QdrantConnectionSettings
    private let transport: QdrantTransport
    private let timeout: @Sendable () -> TimeInterval
    private let lock = NSLock()
    private var version: String?

    public init(
        settings: QdrantConnectionSettings,
        transport: QdrantTransport,
        timeout: @escaping @Sendable () -> TimeInterval
    ) {
        self.settings = settings
        self.transport = transport
        self.timeout = timeout
    }

    public var serverVersion: String? {
        lock.withLock { version }
    }

    public func cancelAll() {
        transport.cancelAll()
    }

    public func connect(requestTimeout: @Sendable () -> TimeInterval) async throws {
        let root = try await checked(send(method: "GET", path: "/", timeoutInterval: requestTimeout()))
        if let found = (root.json as? [String: Any])?["version"] as? String {
            lock.withLock { version = found }
        }
        _ = try await checked(send(method: "GET", path: "/collections", timeoutInterval: requestTimeout()))
    }

    // `/healthz` answers without the key, so a revoked key would leave the session looking live.
    public func ping() async throws {
        _ = try await checked(send(method: "GET", path: "/collections"))
    }

    public func collectionNames() async throws -> [String] {
        QdrantSchema.collectionNames(from: try await checked(send(method: "GET", path: "/collections")).json)
    }

    // The config and indexed fields alone: enough for a row count, the DDL and the index list.
    public func collectionInfo(named name: String) async throws -> QdrantCollection {
        let info = try await checked(send(method: "GET", path: collectionPath(name)))
        return QdrantCollection.parse(name: name, info: info.json)
    }

    // Fields nobody indexed are only visible in the points, so a sample of them fills in the columns.
    public func collection(named name: String) async throws -> QdrantCollection {
        let info = try await checked(send(method: "GET", path: collectionPath(name)))
        let sample = try await scroll(
            collection: name,
            body: ["limit": Self.sampleSize, "with_payload": true, "with_vector": false]
        )
        return QdrantCollection.parse(name: name, info: info.json, sample: sample.points)
    }

    public func scroll(
        collection: String,
        body: [String: Any],
        limit: JSONReplyLimit? = nil
    ) async throws -> QdrantScrollPage {
        let response = try await post("\(collectionPath(collection))/points/scroll", body, limit: limit)
        let result = (response.json as? [String: Any])?["result"] as? [String: Any]
        let points = (result?["points"] as? [Any] ?? []).compactMap(QdrantPoint.parse)
        let next = result?["next_page_offset"]
        return QdrantScrollPage(points: points, nextCursor: next is NSNull ? nil : next, limited: response.limited)
    }

    public func query(collection: String, body: [String: Any]) async throws -> [QdrantPoint] {
        try await query(collection: collection, body: body, limit: nil).points
    }

    func query(collection: String, body: [String: Any], limit: JSONReplyLimit?) async throws -> QdrantPointPage {
        let response = try await post("\(collectionPath(collection))/points/query", body, limit: limit)
        return QdrantPointPage(
            points: QdrantPoint.list(fromResponse: response.json) ?? [], limited: response.limited, limit: limit
        )
    }

    public func count(collection: String, filter: [String: Any]?) async throws -> Int {
        var body: [String: Any] = ["exact": true]
        if let filter {
            body["filter"] = filter
        }
        let response = try await post("\(collectionPath(collection))/points/count", body)
        let result = (response.json as? [String: Any])?["result"] as? [String: Any]
        guard let count = result?["count"] as? Int, count >= 0 else {
            throw QdrantError.malformedResponse(String(localized: "Qdrant answered a count without a number."))
        }
        return count
    }

    public func execute(_ request: QdrantConsoleRequest, limit: JSONReplyLimit? = nil) async throws -> QdrantHTTPResponse {
        try await checked(send(
            method: request.method, path: request.path, body: request.body.map { Data($0.utf8) }, limit: limit
        ))
    }

    private func post(
        _ path: String,
        _ body: [String: Any],
        limit: JSONReplyLimit? = nil
    ) async throws -> QdrantHTTPResponse {
        try await checked(send(method: "POST", path: path, body: try QdrantJSON.data(body), limit: limit))
    }

    private func collectionPath(_ name: String) -> String {
        "/collections/\(QdrantPathEncoding.segment(name))"
    }

    private func send(
        method: String,
        path: String,
        body: Data? = nil,
        limit: JSONReplyLimit? = nil
    ) async throws -> QdrantHTTPResponse {
        try await send(method: method, path: path, body: body, timeoutInterval: timeout(), limit: limit)
    }

    private func send(
        method: String,
        path: String,
        body: Data? = nil,
        timeoutInterval: TimeInterval,
        limit: JSONReplyLimit? = nil
    ) async throws -> QdrantHTTPResponse {
        guard let url = QdrantPathEncoding.resolve(path, against: try settings.baseURL()) else {
            throw QdrantError.configuration(String(format: String(localized: "Invalid path: %@"), path))
        }
        var headers = settings.headers
        headers["Accept"] = "application/json"
        if body != nil {
            headers["Content-Type"] = "application/json"
        }
        return try await transport.send(
            QdrantHTTPRequest(
                method: method,
                url: url,
                headers: headers,
                body: body,
                timeoutInterval: timeoutInterval
            ),
            limit: limit
        )
    }

    private func checked(_ response: QdrantHTTPResponse) throws -> QdrantHTTPResponse {
        guard (200..<300).contains(response.statusCode) else {
            throw QdrantError.from(status: response.statusCode, body: response.body)
        }
        return response
    }
}
