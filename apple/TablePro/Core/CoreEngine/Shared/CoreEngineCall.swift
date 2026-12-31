import Foundation
import TableProFFI

nonisolated enum CoreEngineCall {
    // A cancelled Swift task doesn't reach the core on its own, so the token carries it. The engine maps the error.
    static func run<Value: Sendable>(
        mapError: (any Error) -> any Error,
        _ body: (CancelToken) async throws -> Value
    ) async throws -> Value {
        let token = CancelToken()
        do {
            return try await withTaskCancellationHandler {
                try await body(token)
            } onCancel: {
                token.cancel()
            }
        } catch {
            throw mapError(error)
        }
    }
}
