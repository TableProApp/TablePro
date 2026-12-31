import Foundation
import TableProFFI

nonisolated enum OracleEngineCall {
    static func run<Value: Sendable>(
        _ stage: OracleEngineErrorMapping.Stage = .statement(heldTransaction: false),
        _ body: (CancelToken) async throws -> Value
    ) async throws -> Value {
        try await CoreEngineCall.run(mapError: { OracleEngineErrorMapping(stage: stage).error(for: $0) }, body)
    }
}
