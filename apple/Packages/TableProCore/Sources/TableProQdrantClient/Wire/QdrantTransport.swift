import Foundation
import TableProWireIO

public struct QdrantHTTPRequest: Sendable, Equatable {
    public let method: String
    public let url: URL
    public let headers: [String: String]
    public let body: Data?
    public let timeoutInterval: TimeInterval

    public init(method: String, url: URL, headers: [String: String], body: Data?, timeoutInterval: TimeInterval) {
        self.method = method
        self.url = url
        self.headers = headers
        self.body = body
        self.timeoutInterval = timeoutInterval
    }
}

public struct QdrantHTTPResponse: Sendable, Equatable {
    public let statusCode: Int
    public let body: Data
    // Set for a read under a limit, whose body ends after the last row kept when it was cut.
    public let limited: QdrantLimitedRead?

    public init(statusCode: Int, body: Data, limited: QdrantLimitedRead? = nil) {
        self.statusCode = statusCode
        self.body = body
        self.limited = limited
    }

    public var json: Any? {
        try? JSONSerialization.jsonObject(with: body, options: [.fragmentsAllowed])
    }

    public var text: String {
        String(data: body, encoding: .utf8) ?? ""
    }
}

public struct QdrantLimitedRead: Sendable, Equatable {
    public let isCut: Bool
    public let rows: Int
    public let bytes: Int

    public init(isCut: Bool, rows: Int, bytes: Int) {
        self.isCut = isCut
        self.rows = rows
        self.bytes = bytes
    }
}

public protocol QdrantTransport: Sendable {
    // `limit` nil reads the whole reply.
    func send(_ request: QdrantHTTPRequest, limit: JSONReplyLimit?) async throws -> QdrantHTTPResponse
    func cancelAll()
}
