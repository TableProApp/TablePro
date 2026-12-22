import Foundation
import TableProHTTP

// The per-task delegate of a request sent with `data(for:delegate:startGate:)`. It lists the task in the driver's
// registry from the moment it exists until `finish()`. Compiled only into the drivers that link TableProHTTP.
nonisolated class PluginTrackedTaskDelegate: PluginRedirectRefusingDelegate, @unchecked Sendable {
    let startGate = RequestStartGate()
    private let registry: PluginURLSessionTaskRegistry
    private let lock = NSLock()
    private var task: URLSessionTask?

    init(registry: PluginURLSessionTaskRegistry) {
        self.registry = registry
    }

    func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
        startGate.adopt(task)
        lock.withLock { self.task = task }
        registry.add(task)
    }

    func finish() {
        guard let task = lock.withLock({ task }) else { return }
        registry.remove(task)
    }
}
