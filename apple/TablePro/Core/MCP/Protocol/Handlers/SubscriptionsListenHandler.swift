import Foundation
import os
import TableProMCP

public struct SubscriptionsListenHandler: MCPMethodHandler {
    public static let method = "subscriptions/listen"
    public static let requiredScopes: Set<MCPScope> = []
    public static let isAvailableToLegacyClients = false

    private static let logger = Logger(subsystem: "com.TablePro", category: "MCP.Subscriptions")

    private let subscriptions: MCPSubscriptionRegistry

    public init(subscriptions: MCPSubscriptionRegistry) {
        self.subscriptions = subscriptions
    }

    public func handle(params: JsonValue?, context: MCPRequestContext) async throws -> MCPResult {
        guard let subscriptionId = MCPSubscriptionId(requestId: context.requestId) else {
            throw MCPProtocolError.invalidParams(detail: "subscriptions/listen requires a non-null request id")
        }
        let requested = try MCPSubscriptionFilter.decode(params: params)
        let honoured = requested.honoured(for: context.principal)
        try await context.throwIfCancelled()

        await context.responder.beginStream()
        await context.responder.emit(
            MCPSubscriptionNotification.acknowledgment(subscriptionId: subscriptionId, filter: honoured)
        )

        let stream = MCPSubscriptionStream(subscriptionId: subscriptionId)
        let acknowledged = await subscriptions.open(
            stream,
            filter: honoured,
            responder: context.responder,
            principal: context.principal
        )
        Self.logger.debug(
            """
            subscriptions/listen id=\(subscriptionId.description, privacy: .public) \
            honoured=\(acknowledged.asJsonValue.jsonString(), privacy: .private)
            """
        )

        await awaitClosure(stream, cancellation: context.cancellation)

        var closed = MCPResult.empty
        closed.meta.subscriptionId = context.requestId
        return closed
    }

    private func awaitClosure(_ stream: MCPSubscriptionStream, cancellation: MCPCancellationToken) async {
        let registry = subscriptions
        await cancellation.onCancel { _ in
            await registry.close(stream)
        }
        await withTaskCancellationHandler {
            await registry.awaitClosure(stream)
        } onCancel: {
            Task { await registry.close(stream) }
        }
        await registry.close(stream)
    }
}
