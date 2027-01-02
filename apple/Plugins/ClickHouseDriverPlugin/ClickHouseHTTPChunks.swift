import Foundation
import TableProHTTP
import TableProPluginKit

// The response body of a streaming read, as the bytes the socket produced. `AsyncBytes.lines` replaces bytes that are
// not UTF-8, and its bytes one at a time take 44s for a million rows where this takes 0.18s. It is the task's delegate,
// not the session's, so the driver's own still answers the server trust challenge.
//
// With a `HeldBackSession` the download stops while the reader is far behind, so a slow writer downstream keeps at most
// a few megabytes waiting here.
nonisolated internal final class ClickHouseHTTPChunks: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    // An error body is text the user reads, not a result. Its last bytes are kept, because a failure on 25.10 and later
    // can arrive as HTTP 500 with the rows written so far ahead of the text.
    private static let errorBodyByteCap = 65_536

    private let stream: AsyncThrowingStream<Data, Error>
    private let continuation: AsyncThrowingStream<Data, Error>.Continuation
    private let lock = NSLock()
    private var task: URLSessionDataTask?
    private let held: HeldBackSession?
    private let requestTimeout: TimeInterval
    private var failureStatusCode: Int?
    private var failureBody = Data()
    private var responseHeaders: [String: String] = [:]

    // `held` is given with its own `urlSession` as the session.
    // `requestBox` is how a caller whose task this one is not reaches the request: one it cancelled before the request
    // was made cancels the request as it is made, before it can be sent.
    internal init(
        session: URLSession,
        request: URLRequest,
        held: HeldBackSession? = nil,
        requestBox: PluginURLSessionTaskBox? = nil
    ) {
        (stream, continuation) = AsyncThrowingStream<Data, Error>.makeStream()
        self.held = held
        requestTimeout = request.timeoutInterval
        super.init()

        let dataTask = session.dataTask(with: request)
        dataTask.delegate = self
        lock.withLock { task = dataTask }
        continuation.onTermination = { _ in dataTask.cancel() }
        requestBox?.set(dataTask)
    }

    // Set before the first chunk is handed over, so a reader can look at it from there on.
    internal var headers: [String: String] {
        lock.withLock { responseHeaders }
    }

    internal func headerValue(_ name: String) -> String? {
        headers.first { $0.key.caseInsensitiveCompare(name) == .orderedSame }?.value
    }

    // The transfer is torn down on every way out, a thrown error and a cancellation included. A reader that walks away
    // can leave the session held, and the connection would stay open.
    internal func forEachChunk(_ body: (Data) async throws -> Void) async throws {
        defer { endTransfer() }
        try await startTransfer()
        for try await chunk in stream {
            try await body(chunk)
            held?.finishedReading(chunk.count)
        }
    }

    internal func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        let httpResponse = response as? HTTPURLResponse
        let fields = ClickHousePluginDriver.headerFields(httpResponse)
        lock.withLock {
            responseHeaders = fields
            if let httpResponse, ClickHousePluginDriver.isFailure(httpResponse) {
                failureStatusCode = httpResponse.statusCode
            }
        }
        completionHandler(.allow)
    }

    internal func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        let isFailure = lock.withLock { () -> Bool in
            guard failureStatusCode != nil else { return false }
            failureBody.append(data)
            if failureBody.count > Self.errorBodyByteCap {
                failureBody = Data(failureBody.suffix(Self.errorBodyByteCap))
            }
            return true
        }
        guard !isFailure else { return }

        held?.received(data.count)
        continuation.yield(data)
    }

    internal func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let failure = lock.withLock { () -> Error? in
            guard let statusCode = failureStatusCode else {
                return error.map { held?.explained($0, requestTimeout: requestTimeout) ?? $0 }
            }
            let body = String(decoding: failureBody, as: UTF8.self) // swiftlint:disable:this optional_data_string_conversion
            let exceptionCode = responseHeaders.first {
                $0.key.caseInsensitiveCompare(ClickHousePluginDriver.exceptionCodeHeader) == .orderedSame
            }?.value
            return ClickHouseError.httpFailure(statusCode: statusCode, body: body, exceptionCode: exceptionCode)
        }
        guard let failure else {
            continuation.finish()
            return
        }
        continuation.finish(throwing: failure)
    }

    // A task cancelled before `resume()` never sends its request, and a resumed one may already have.
    private func startTransfer() async throws {
        let dataTask = lock.withLock { task }
        try await withTaskCancellationHandler {
            try Task.checkCancellation()
            dataTask?.resume()
        } onCancel: {
            dataTask?.cancel()
        }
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
