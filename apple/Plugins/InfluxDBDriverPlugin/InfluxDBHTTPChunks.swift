import Foundation
import TableProHTTP
import TableProInfluxDBCore

// The body of a streamed read as the socket delivers it. It is the task's delegate, not the session's, so the
// session's own delegate still answers the server trust challenge. With a `HeldBackSession` the download stops while
// the decoder is far behind.
final class InfluxDBHTTPChunks: PluginRedirectRefusingDelegate, URLSessionDataDelegate, @unchecked Sendable {
    // An error body is a message for the user; InfluxDB's run to a few hundred bytes.
    private static let errorBodyByteCap = 65_536

    private let stream: AsyncThrowingStream<Data, Error>
    private let continuation: AsyncThrowingStream<Data, Error>.Continuation
    private let lock = NSLock()
    private var task: URLSessionDataTask?
    private let held: HeldBackSession?
    private let requestTimeout: TimeInterval
    private var refusal: Error?
    private var failedResponse: HTTPURLResponse?
    private var failureBody = Data()

    // Takes over the task's delegate; the caller resumes it.
    init(task: URLSessionDataTask, held: HeldBackSession? = nil) {
        (stream, continuation) = AsyncThrowingStream<Data, Error>.makeStream()
        self.task = task
        self.held = held
        requestTimeout = task.originalRequest?.timeoutInterval ?? 0
        super.init()
        task.delegate = self
        continuation.onTermination = { _ in task.cancel() }
    }

    // The task is torn down on every way out. A reader that throws can leave the session held, which would keep the
    // connection open.
    func forEachChunk(_ body: (Data) async throws -> Void) async throws {
        defer { endTransfer() }
        for try await chunk in stream {
            try await body(chunk)
            held?.finishedReading(chunk.count)
        }
    }

    func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        guard let http = response as? HTTPURLResponse else {
            lock.withLock { refusal = InfluxError.malformedResponse("Not an HTTP response") }
            completionHandler(.cancel)
            return
        }
        if !(200 ..< 300).contains(http.statusCode) {
            lock.withLock { failedResponse = http }
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        let isFailure = lock.withLock { () -> Bool in
            guard failedResponse != nil else { return false }
            if failureBody.count < Self.errorBodyByteCap {
                failureBody.append(data.prefix(Self.errorBodyByteCap - failureBody.count))
            }
            return true
        }
        guard !isFailure else { return }

        held?.received(data.count)
        continuation.yield(data)
    }

    // The same error `send` gives for the same response, so a refused statement reads alike on both paths.
    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let failure = lock.withLock { () -> Error? in
            if let refusal { return refusal }
            if let error { return held?.explained(error, requestTimeout: requestTimeout) ?? error }
            guard let response = failedResponse else { return nil }
            return InfluxDBResponse(statusCode: response.statusCode, headers: response.allHeaderFields, data: failureBody)
                .error
        }
        guard let failure else {
            continuation.finish()
            return
        }
        continuation.finish(throwing: failure)
    }

    private func endTransfer() {
        let outstanding = lock.withLock { () -> URLSessionDataTask? in
            let current = task
            task = nil
            return current
        }
        outstanding?.cancel()
        held?.finish()
        continuation.finish()
    }
}
