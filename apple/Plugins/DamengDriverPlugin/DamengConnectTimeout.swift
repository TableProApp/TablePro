import Foundation

struct DamengConnectTimeout: Equatable, Sendable {
    static let defaultMilliseconds = 30_000

    let milliseconds: Int
    let reconnectMilliseconds: Int

    init(additionalFields: [String: String]) {
        milliseconds = PluginConnectTimeout.milliseconds(in: additionalFields, default: Self.defaultMilliseconds)
        reconnectMilliseconds = PluginConnectTimeout.configuredMilliseconds(
            in: additionalFields,
            default: Self.defaultMilliseconds
        )
    }
}

final class DamengConnectGate: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, any Error>?
    private var settled = false
    private var terminalError: (any Error)?

    func arm(_ continuation: CheckedContinuation<Void, any Error>) {
        let error: (any Error)? = lock.withLock {
            guard !settled else { return terminalError ?? CancellationError() }
            self.continuation = continuation
            return nil
        }
        if let error { continuation.resume(throwing: error) }
    }

    func finish(with result: Result<Void, any Error>) {
        take()?.resume(with: result)
    }

    func fail(_ error: any Error, beforeResume: () -> Void) {
        let resolution: (won: Bool, continuation: CheckedContinuation<Void, any Error>?) = lock.withLock {
            guard !settled else { return (false, nil) }
            settled = true
            terminalError = error
            defer { continuation = nil }
            return (true, continuation)
        }
        guard resolution.won else { return }
        beforeResume()
        resolution.continuation?.resume(throwing: error)
    }

    private func take() -> CheckedContinuation<Void, any Error>? {
        lock.withLock {
            guard !settled else { return nil }
            settled = true
            defer { continuation = nil }
            return continuation
        }
    }
}
