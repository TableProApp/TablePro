import Foundation
import TableProHTTP
import TableProInfluxDBCore
import TableProPluginKit

internal struct InfluxDBResponse {
    let statusCode: Int
    let headers: [AnyHashable: Any]
    let data: Data

    var isSuccess: Bool { (200 ..< 300).contains(statusCode) }

    func header(_ name: String) -> String? {
        headers.first { ($0.key as? String)?.caseInsensitiveCompare(name) == .orderedSame }?.value as? String
    }

    var error: InfluxError {
        let message = InfluxResponseDecoder.errorMessage(from: data)
        if statusCode == 401 || statusCode == 403 { return .unauthorized(message) }
        return .server(status: statusCode, message: message)
    }
}

internal final class InfluxDBConnection: @unchecked Sendable {
    let baseURL: URL
    let credentials: InfluxCredentials

    private let lock = NSLock()
    private var session: URLSession?
    // A streamed read holds one response for as long as its consumer takes, and a suspended task still counts toward
    // the resource limit, so streams run on a session that keeps the system default.
    private var streamSession: URLSession?
    private let inFlight = PluginURLSessionTaskRegistry()
    private let queryTimeout: HttpQueryTimeoutBox
    private let tlsDelegate: PluginServerTrustDelegate

    init(
        baseURL: URL,
        credentials: InfluxCredentials,
        tlsDelegate: PluginServerTrustDelegate,
        connectTimeout: TimeInterval,
        queryTimeout: HttpQueryTimeoutBox
    ) {
        self.baseURL = baseURL
        self.credentials = credentials
        self.queryTimeout = queryTimeout
        self.tlsDelegate = tlsDelegate
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = connectTimeout
        configuration.timeoutIntervalForResource = HttpQueryTimeout.sessionResourceTimeout
        session = URLSession(configuration: configuration, delegate: tlsDelegate, delegateQueue: nil)
        // The session made its own copy of the configuration above.
        configuration.timeoutIntervalForResource = URLSessionConfiguration.default.timeoutIntervalForResource
        streamSession = URLSession(configuration: configuration, delegate: tlsDelegate, delegateQueue: nil)
    }

    func close() {
        cancelAll()
        lock.withLock {
            session?.invalidateAndCancel()
            session = nil
            streamSession?.invalidateAndCancel()
            streamSession = nil
        }
    }

    func cancelAll() {
        inFlight.cancelAll()
    }

    func send(_ request: InfluxRequest, timeout: TimeInterval? = nil) async throws -> InfluxDBResponse {
        let urlRequest = try makeURLRequest(request, timeout: timeout)
        let taskBox = PluginURLSessionTaskBox()
        inFlight.add(taskBox)
        defer { inFlight.remove(taskBox) }
        return try await withTaskCancellationHandler {
            try await perform(urlRequest, taskBox: taskBox)
        } onCancel: {
            taskBox.cancel()
        }
    }

    private func perform(_ request: URLRequest, taskBox: PluginURLSessionTaskBox) async throws -> InfluxDBResponse {
        try await withCheckedThrowingContinuation { continuation in
            // Made under the lock `close()` invalidates with: a task asked of an invalidated session raises.
            let task: URLSessionDataTask? = lock.withLock {
                session?.dataTask(with: request) { [tlsDelegate] data, response, error in
                    taskBox.finish()
                    if let error {
                        let cancelled = (error as? URLError)?.code == .cancelled
                        let refusal: Error? = cancelled ? tlsDelegate.takeRefusal() : nil
                        continuation.resume(throwing: refusal ?? (cancelled ? CancellationError() : error))
                        return
                    }
                    guard let http = response as? HTTPURLResponse else {
                        continuation.resume(throwing: InfluxError.malformedResponse("Not an HTTP response"))
                        return
                    }
                    continuation.resume(returning: InfluxDBResponse(
                        statusCode: http.statusCode,
                        headers: http.allHeaderFields,
                        data: data ?? Data()
                    ))
                }
            }
            guard let task else {
                continuation.resume(throwing: InfluxError.notConnected)
                return
            }
            taskBox.set(task)
            task.resume()
        }
    }

    // The body chunk by chunk, the next one read only once `body` returns. A status outside 2xx throws what `send`'s
    // caller would, and `cancelAll` stops it like any other request. `holdsBack` is for a reader that waits on a
    // destination; a page read into memory keeps the shared session and its open connection.
    func stream(_ request: InfluxRequest, holdsBack: Bool = false, body: (Data) async throws -> Void) async throws {
        let urlRequest = try makeURLRequest(request, timeout: nil)
        let taskBox = PluginURLSessionTaskBox()
        inFlight.add(taskBox)
        defer { inFlight.remove(taskBox) }
        // Made under the lock `close()` invalidates with, as in `perform`.
        let (held, created) = lock.withLock { () -> (HeldBackSession?, URLSessionDataTask?) in
            guard let streamSession else { return (nil, nil) }
            let held = holdsBack ? HeldBackSession(like: streamSession) : nil
            return (held, (held?.urlSession ?? streamSession).dataTask(with: urlRequest))
        }
        guard let task = created else { throw InfluxError.notConnected }
        let chunks = InfluxDBHTTPChunks(task: task, held: held)
        try await withTaskCancellationHandler {
            taskBox.set(task)
            task.resume()
            do {
                try await chunks.forEachChunk(body)
            } catch let error as URLError where error.code == .cancelled {
                if let refusal = tlsDelegate.takeRefusal() { throw refusal }
                throw CancellationError()
            }
            // A cancelled reader ends the chunk sequence without an error.
            try Task.checkCancellation()
        } onCancel: {
            taskBox.cancel()
        }
    }

    private func makeURLRequest(_ request: InfluxRequest, timeout: TimeInterval?) throws -> URLRequest {
        guard let url = request.url(base: baseURL) else {
            throw InfluxError.invalidURL(baseURL.absoluteString + request.path)
        }
        var urlRequest = URLRequest(url: url)
        urlRequest.httpMethod = request.method
        urlRequest.httpBody = request.body
        urlRequest.timeoutInterval = timeout ?? queryTimeout.requestTimeoutInterval
        for (name, value) in request.headers {
            urlRequest.setValue(value, forHTTPHeaderField: name)
        }
        return urlRequest
    }
}
