import Foundation
import TableProPluginKit

// The response body of a streaming read, as the bytes the socket produced. `AsyncBytes.lines` replaces bytes that are
// not UTF-8, and its bytes one at a time take 44s for a million rows where this takes 0.18s. It is the task's delegate,
// not the session's, so the driver's own still answers the server trust challenge.
//
// The transfer pauses only once the reader is far behind, so a slow writer downstream stops the download. URLSession
// can lose the end of a transfer that is paused as its last bytes arrive: the task stays running, no resume wakes it,
// and the read fails at its timeout. Pausing at every chunk hit that once in about 7,000 reads of three rows, never
// pausing not once in 160,000 (macOS 27.0, ClickHouse 26.8).
nonisolated internal final class ClickHouseHTTPChunks: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    // An error body is text the user reads, not a result. Its last bytes are kept, because a failure on 25.10 and later
    // can arrive as HTTP 500 with the rows written so far ahead of the text.
    private static let errorBodyByteCap = 65_536

    // What arrived and is not read yet.
    struct Backlog {
        static let pauseByteCount = 4_194_304
        static let resumeByteCount = 1_048_576

        private var byteCount = 0
        private var isPaused = false

        // True when the transfer has to pause.
        mutating func received(_ count: Int) -> Bool {
            byteCount += count
            guard !isPaused, byteCount >= Self.pauseByteCount else { return false }
            isPaused = true
            return true
        }

        // True when the transfer has to go on.
        mutating func finishedReading(_ count: Int) -> Bool {
            byteCount -= count
            guard isPaused, byteCount <= Self.resumeByteCount else { return false }
            isPaused = false
            return true
        }
    }

    private let stream: AsyncThrowingStream<Data, Error>
    private let continuation: AsyncThrowingStream<Data, Error>.Continuation
    private let lock = NSLock()
    private var task: URLSessionDataTask?
    private var backlog = Backlog()
    private var failureStatusCode: Int?
    private var failureBody = Data()
    private var responseHeaders: [String: String] = [:]

    // `requestBox` is how a caller whose task this one is not reaches the request: one it cancelled before the request
    // was made cancels the request as it is made, before it can be sent.
    internal init(session: URLSession, request: URLRequest, requestBox: PluginURLSessionTaskBox? = nil) {
        (stream, continuation) = AsyncThrowingStream<Data, Error>.makeStream()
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
    // can leave the task suspended mid-body, and the connection would stay open until the driver disconnects.
    internal func forEachChunk(_ body: (Data) async throws -> Void) async throws {
        defer { endTransfer() }
        try await startTransfer()
        for try await chunk in stream {
            try await body(chunk)
            lock.withLock {
                if backlog.finishedReading(chunk.count) { task?.resume() }
            }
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

        // Counted before the reader sees the chunk, so the reader never takes off bytes that are not on the count yet.
        lock.withLock {
            if backlog.received(data.count) { dataTask.suspend() }
        }
        continuation.yield(data)
    }

    internal func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let failure = lock.withLock { () -> Error? in
            guard let statusCode = failureStatusCode else { return error }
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
        continuation.finish()
    }
}
