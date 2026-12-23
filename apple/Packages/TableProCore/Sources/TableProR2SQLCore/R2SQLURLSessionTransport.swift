import Foundation
import TableProHTTP
import TableProWireIO

/// Sends R2 SQL requests with a per-task delegate, so cancelling the Swift task that
/// awaits a request cancels its URL task, and keeps every task in flight so `cancelAll` stops each
/// one. A single stored task handle cancelled whichever request started last, which on a live
/// connection is as often a sidebar metadata read as the query the user stopped.
public final class URLSessionR2SQLTransport: R2SQLTransport, @unchecked Sendable {
    private let session: URLSession
    private let lock = NSLock()
    private var inFlight: [ObjectIdentifier: URLSessionTask] = [:]

    public init(configuration: URLSessionConfiguration = .ephemeral, resourceTimeout: TimeInterval) {
        configuration.timeoutIntervalForRequest = resourceTimeout
        configuration.timeoutIntervalForResource = resourceTimeout
        session = URLSession(configuration: configuration)
    }

    deinit {
        session.invalidateAndCancel()
    }

    public func cancelAll() {
        let tasks = lock.withLock { Array(inFlight.values) }
        tasks.forEach { $0.cancel() }
    }

    public func send(_ request: R2SQLHTTPRequest, limit: JSONReplyLimit?) async throws -> R2SQLHTTPResponse {
        var urlRequest = URLRequest(url: request.url)
        urlRequest.httpMethod = "POST"
        urlRequest.httpBody = request.body
        urlRequest.timeoutInterval = request.timeoutInterval
        for (name, value) in request.headers {
            urlRequest.setValue(value, forHTTPHeaderField: name)
        }

        let tracker = TaskTracker(transport: self)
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
            guard let httpResponse = response as? HTTPURLResponse else {
                throw R2SQLError.transport("R2 SQL answered with something other than HTTP.")
            }
            return R2SQLHTTPResponse(statusCode: httpResponse.statusCode, body: body, isCut: isCut)
        } catch let error as URLError where error.code == .cancelled {
            throw R2SQLError.cancelled
        } catch let error as URLError {
            throw R2SQLError.transport(error.localizedDescription)
        }
    }

    var inFlightCount: Int {
        lock.withLock { inFlight.count }
    }

    fileprivate func register(_ task: URLSessionTask) {
        lock.withLock { inFlight[ObjectIdentifier(task)] = task }
    }

    fileprivate func unregister(_ task: URLSessionTask) {
        lock.withLock { inFlight[ObjectIdentifier(task)] = nil }
    }
}

private final class TaskTracker: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    let startGate = RequestStartGate()
    private weak var transport: URLSessionR2SQLTransport?
    private let lock = NSLock()
    private var task: URLSessionTask?

    init(transport: URLSessionR2SQLTransport) {
        self.transport = transport
    }

    func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
        startGate.adopt(task)
        lock.withLock { self.task = task }
        transport?.register(task)
    }

    // A redirect would carry the API token to wherever it points.
    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        completionHandler(nil)
    }

    func finish() {
        guard let task = lock.withLock({ task }) else { return }
        transport?.unregister(task)
    }
}
