import Foundation
import TableProWireIO

public extension URLSession {
    // One request whose JSON reply is read only until its rows cross `limit`. Then the transfer is cancelled, so the
    // rest never reaches the client. A status outside 2xx carries a message instead of rows and is read whole.
    // Cancelling ends it with `URLError.cancelled`, and a request that a cancel came before is never sent.
    // `delegate` gets the task through `urlSession(_:didCreateTask:)`, and every call but the data and the task's end.
    //
    // `bytes(for:delegate:)` can't do this: when its task is cancelled before `didCreateTask` returns, the task's end
    // goes to `delegate` and the call never returns. Measured on macOS 27.0: 1,000 of 1,000.
    func limitedJSONReply(
        for request: URLRequest,
        delegate: any URLSessionTaskDelegate,
        limit: JSONReplyLimit
    ) async throws -> (LimitedJSONReply, URLResponse) {
        let task = dataTask(with: request)
        let reading = LimitedReading(limit, delegate: delegate)
        task.delegate = reading
        delegate.urlSession?(self, didCreateTask: task)
        let answer = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                reading.start(task, continuation)
            }
        } onCancel: {
            task.cancel()
        }
        // Cancelled while the last row was measured, with no byte left to wait for.
        if Task.isCancelled { throw URLError(.cancelled) }
        return answer
    }
}

// Reads each chunk before it lets the session's delegate queue go on, which holds the download to the reader's pace.
private final class LimitedReading: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    typealias Answer = (LimitedJSONReply, URLResponse)

    private let delegate: any URLSessionTaskDelegate
    private var reader: JSONReplyReader
    private var refusal = Data()
    private var continuation: CheckedContinuation<Answer, any Error>?

    init(_ limit: JSONReplyLimit, delegate: any URLSessionTaskDelegate) {
        self.delegate = delegate
        reader = JSONReplyReader(limit)
    }

    // After `resume()` only the delegate queue touches the state. A task cancelled earlier still reports its end.
    func start(_ task: URLSessionDataTask, _ continuation: CheckedContinuation<Answer, any Error>) {
        self.continuation = continuation
        task.resume()
    }

    override func responds(to selector: Selector!) -> Bool {
        super.responds(to: selector) || delegate.responds(to: selector)
    }

    override func forwardingTarget(for selector: Selector!) -> Any? {
        delegate.responds(to: selector) ? delegate : super.forwardingTarget(for: selector)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard continuation != nil else { return }
        guard Self.answersRows(dataTask.response) else {
            refusal.append(data)
            return
        }
        reader.read(data)
        // A server that pauses after the last row needed is not waited for.
        if reader.isFinished {
            finish(dataTask)
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        guard let error else { return finish(task) }
        continuation?.resume(throwing: error)
        continuation = nil
    }

    private func finish(_ task: URLSessionTask) {
        if let response = task.response {
            let reply = Self.answersRows(response)
                ? reader.reply()
                : LimitedJSONReply(body: refusal, isCut: false, rows: 0, bytes: 0)
            continuation?.resume(returning: (reply, response))
        } else {
            continuation?.resume(throwing: URLError(.badServerResponse))
        }
        continuation = nil
    }

    private static func answersRows(_ response: URLResponse?) -> Bool {
        (response as? HTTPURLResponse).map { (200 ..< 300).contains($0.statusCode) } ?? false
    }
}
