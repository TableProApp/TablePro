import Foundation

// `data(for:delegate:)` starts its request even when the calling task was cancelled first, so a Stop that lands
// just before the request is made does not stop it. The per-task delegate's `urlSession(_:didCreateTask:)` gets
// the task while it is still suspended, and a task cancelled there never sends its request. Measured: 0 of 400
// sent, against 400 of 400 without the cancel.
public final class RequestStartGate: @unchecked Sendable {
    private let lock = NSLock()
    private var task: URLSessionTask?
    private var isCancelled = false

    public init() {}

    // Called from the per-task delegate's `urlSession(_:didCreateTask:)`.
    public func adopt(_ task: URLSessionTask) {
        let cancelsNow = lock.withLock {
            self.task = task
            return isCancelled
        }
        if cancelsNow { task.cancel() }
    }

    func cancel() {
        let pending = lock.withLock {
            isCancelled = true
            return task
        }
        pending?.cancel()
    }
}

public extension URLSession {
    // `delegate` has to hand its task to `startGate` from `urlSession(_:didCreateTask:)`. A cancelled task ends with
    // `URLError.cancelled`, as `data(for:delegate:)` does.
    func data(
        for request: URLRequest,
        delegate: any URLSessionTaskDelegate,
        startGate: RequestStartGate
    ) async throws -> (Data, URLResponse) {
        try await withTaskCancellationHandler {
            try await data(for: request, delegate: delegate)
        } onCancel: {
            startGate.cancel()
        }
    }
}
