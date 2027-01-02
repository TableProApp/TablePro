import Foundation

// One request's answer a chunk at a time, downloaded no faster than its reader takes it.
public final class HeldBackBody: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let held: HeldBackSession
    private let request: URLRequest
    private let chunks: AsyncThrowingStream<Data, any Error>
    private let continuation: AsyncThrowingStream<Data, any Error>.Continuation
    private let lock = NSLock()
    private var response: HTTPURLResponse?

    // `session` lends what `HeldBackSession` borrows. Its delegate still answers redirects and the server's certificate.
    public init(_ request: URLRequest, like session: URLSession) {
        self.request = request
        held = HeldBackSession(like: session)
        (chunks, continuation) = AsyncThrowingStream<Data, any Error>.makeStream()
        super.init()
    }

    // Call it once. `body` runs for each chunk, whatever the status, and a throw from it ends the transfer.
    public func read(_ body: (HTTPURLResponse, Data) async throws -> Void) async throws -> HTTPURLResponse {
        let task = held.urlSession.dataTask(with: request)
        task.delegate = self
        defer {
            task.cancel()
            held.finish()
        }
        try Task.checkCancellation()
        task.resume()
        for try await chunk in chunks {
            try await body(try received(), chunk)
            held.finishedReading(chunk.count)
        }
        // A cancelled reader ends the chunks without an error.
        try Task.checkCancellation()
        return try received()
    }

    private func received() throws -> HTTPURLResponse {
        guard let response = lock.withLock({ response }) else { throw URLError(.badServerResponse) }
        return response
    }

    public func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        lock.withLock { self.response = response as? HTTPURLResponse }
        completionHandler(.allow)
    }

    public func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        held.received(data.count)
        continuation.yield(data)
    }

    public func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        continuation.finish(throwing: error.map { held.explained($0, requestTimeout: request.timeoutInterval) })
    }
}

// The lines of a body that arrives in chunks. Only LF and CRLF end one: a JSON text may hold U+2028 as it is, which
// `AsyncLineSequence` also takes for the end of a line.
public struct ByteLines: Sendable {
    private var unfinished = Data()

    public init() {}

    public mutating func take(_ chunk: Data) -> [Data] {
        var lines: [Data] = []
        var start = chunk.startIndex
        while let end = chunk[start...].firstIndex(of: 0x0A) {
            lines.append(Self.withoutCarriageReturn(unfinished + chunk[start..<end]))
            unfinished = Data()
            start = chunk.index(after: end)
        }
        unfinished += chunk[start...]
        return lines
    }

    // What follows the last line end, or nil when nothing does.
    public mutating func rest() -> Data? {
        defer { unfinished = Data() }
        return unfinished.isEmpty ? nil : Self.withoutCarriageReturn(unfinished)
    }

    private static func withoutCarriageReturn(_ line: Data) -> Data {
        line.last == 0x0D ? line.dropLast() : line
    }
}
