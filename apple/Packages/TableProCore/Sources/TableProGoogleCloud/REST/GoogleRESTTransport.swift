import Foundation
import TableProHTTP
import TableProWireIO

public struct GoogleRESTRequest: Sendable, Equatable {
    public let method: String
    public let url: URL
    public let headers: [String: String]
    public let body: Data?
    public let timeoutInterval: TimeInterval

    public init(method: String, url: URL, headers: [String: String] = [:], body: Data? = nil, timeoutInterval: TimeInterval) {
        self.method = method
        self.url = url
        self.headers = headers
        self.body = body
        self.timeoutInterval = timeoutInterval
    }
}

public struct GoogleRESTResponse: Sendable, Equatable {
    public let statusCode: Int
    public let headers: [String: String]
    public let body: Data
    // The read stopped at its row or byte limit, so the body ends after the last row kept.
    public let isCut: Bool

    public init(statusCode: Int, headers: [String: String] = [:], body: Data, isCut: Bool = false) {
        self.statusCode = statusCode
        self.headers = headers
        self.body = body
        self.isCut = isCut
    }

    public var isSuccess: Bool {
        (200..<300).contains(statusCode)
    }

    public func header(_ name: String) -> String? {
        headers.first { $0.key.caseInsensitiveCompare(name) == .orderedSame }?.value
    }
}

public protocol GoogleRESTTransport: Sendable {
    // `limit` nil reads the whole reply.
    func send(_ request: GoogleRESTRequest, limit: JSONReplyLimit?) async throws -> GoogleRESTResponse
    func cancelAll()
}

public final class URLSessionGoogleRESTTransport: GoogleRESTTransport, @unchecked Sendable {
    private let session: URLSession
    private let transportError: @Sendable (String) -> any Error
    private let lock = NSLock()
    private var inFlight: [ObjectIdentifier: URLSessionTask] = [:]

    public init(resourceTimeout: TimeInterval, transportError: @escaping @Sendable (String) -> any Error) {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForResource = resourceTimeout
        configuration.httpCookieStorage = nil
        configuration.urlCache = nil
        session = URLSession(configuration: configuration, delegate: GoogleRedirectRefusingDelegate(), delegateQueue: nil)
        self.transportError = transportError
    }

    deinit {
        session.invalidateAndCancel()
    }

    public func cancelAll() {
        let tasks = lock.withLock { Array(inFlight.values) }
        tasks.forEach { $0.cancel() }
    }

    public func send(_ request: GoogleRESTRequest, limit: JSONReplyLimit?) async throws -> GoogleRESTResponse {
        var urlRequest = URLRequest(url: request.url)
        urlRequest.httpMethod = request.method
        urlRequest.httpBody = request.body
        urlRequest.timeoutInterval = request.timeoutInterval
        for (name, value) in request.headers {
            urlRequest.setValue(value, forHTTPHeaderField: name)
        }
        let tracker = GoogleRESTTaskTracker(transport: self)
        defer { tracker.finish() }
        do {
            let body: Data
            let response: URLResponse
            var isCut = false
            if let limit {
                let reply: LimitedJSONReply
                (reply, response) = try await session.limitedJSONReply(
                    for: urlRequest, delegate: tracker, startGate: tracker.startGate, limit: limit
                )
                body = reply.body
                isCut = reply.isCut
            } else {
                (body, response) = try await session.data(for: urlRequest, delegate: tracker, startGate: tracker.startGate)
            }
            guard let http = response as? HTTPURLResponse else {
                throw transportError(String(localized: "The server answered with something other than HTTP."))
            }
            var headers: [String: String] = [:]
            for (key, value) in http.allHeaderFields {
                if let key = key as? String, let value = value as? String { headers[key] = value }
            }
            return GoogleRESTResponse(statusCode: http.statusCode, headers: headers, body: body, isCut: isCut)
        } catch let error as URLError where error.code == .cancelled {
            throw CancellationError()
        } catch let error as URLError {
            throw transportError(error.localizedDescription)
        }
    }

    fileprivate func register(_ task: URLSessionTask) {
        lock.withLock { inFlight[ObjectIdentifier(task)] = task }
    }

    fileprivate func unregister(_ task: URLSessionTask) {
        lock.withLock { inFlight[ObjectIdentifier(task)] = nil }
    }
}

private final class GoogleRESTTaskTracker: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    let startGate = RequestStartGate()
    private weak var transport: URLSessionGoogleRESTTransport?
    private let lock = NSLock()
    private var task: URLSessionTask?

    init(transport: URLSessionGoogleRESTTransport) {
        self.transport = transport
    }

    func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
        startGate.adopt(task)
        lock.withLock { self.task = task }
        transport?.register(task)
    }

    func finish() {
        guard let task = lock.withLock({ task }) else { return }
        transport?.unregister(task)
    }
}
