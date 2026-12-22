import Foundation

nonisolated protocol PluginURLSessionCancellable: AnyObject {
    func cancel()
}

nonisolated extension URLSessionTask: PluginURLSessionCancellable {}

nonisolated final class PluginURLSessionTaskBox: PluginURLSessionCancellable, @unchecked Sendable {
    private let lock = NSLock()
    private var task: (any PluginURLSessionCancellable)?
    private var isCancelled = false

    func set(_ task: any PluginURLSessionCancellable) {
        let shouldCancel = lock.withLock {
            guard !isCancelled else { return true }
            self.task = task
            return false
        }
        if shouldCancel { task.cancel() }
    }

    func finish() {
        lock.withLock { task = nil }
    }

    func cancel() {
        let pending = lock.withLock {
            isCancelled = true
            let current = task
            task = nil
            return current
        }
        pending?.cancel()
    }
}
