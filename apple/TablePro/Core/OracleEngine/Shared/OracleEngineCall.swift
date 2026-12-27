import Foundation
import TableProFFI

nonisolated enum OracleEngineCall {
    // A cancelled Swift task doesn't reach the core on its own, so the token carries it.
    static func run<Value: Sendable>(
        _ stage: OracleEngineErrorMapping.Stage = .statement(heldTransaction: false),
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
            throw OracleEngineErrorMapping(stage: stage).error(for: error)
        }
    }
}
