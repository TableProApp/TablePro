import Foundation

// Every request a driver has in flight. Requests overlap on one connection, as when a read closes its server-side
// cursor in the background, so a driver that kept one task handle would cancel the wrong request, or none.
nonisolated final class PluginURLSessionTaskRegistry: @unchecked Sendable {
    private let lock = NSLock()
    private var inFlight: [ObjectIdentifier: any PluginURLSessionCancellable] = [:]

    func add(_ request: any PluginURLSessionCancellable) {
        lock.withLock { inFlight[ObjectIdentifier(request)] = request }
    }

    func remove(_ request: any PluginURLSessionCancellable) {
        lock.withLock { inFlight[ObjectIdentifier(request)] = nil }
    }

    // A canceled request stays listed until its owner removes it: canceling one twice does nothing.
    func cancelAll() {
        let requests = lock.withLock { Array(inFlight.values) }
        requests.forEach { $0.cancel() }
    }
}
