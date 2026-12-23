import Foundation
import TableProMCP

@MainActor
internal struct MCPServerComposition {
    internal let tokenStore: MCPTokenStore
    internal let rateLimiter: MCPRateLimiter
    internal let authenticator: MCPBearerTokenAuthenticator
    internal let services: MCPToolServices
    internal let activityLedger: MCPClientActivityLedger
    internal let subscriptions: MCPSubscriptionRegistry
    internal let subscriptionEvents: MCPSubscriptionEventSource
    internal let legacyAdapter: MCPLegacyEraAdapter
    internal let dispatcher: MCPProtocolDispatcher
    internal let transport: MCPHttpServerTransport
    internal let socketPath: String

    internal var authPolicy: MCPAuthPolicy {
        services.authPolicy
    }

    internal static func build(port: UInt16, socketPath: String, tokenStore: MCPTokenStore) -> MCPServerComposition {
        let rateLimiter = MCPRateLimiter()
        let authenticator = MCPBearerTokenAuthenticator(tokenStore: tokenStore, rateLimiter: rateLimiter)
        let transport = MCPHttpServerTransport(
            configuration: .loopback(port: port, socketPath: socketPath),
            authenticator: authenticator,
            pairingService: .shared,
            tokenRevoker: tokenStore
        )
        let subscriptions = MCPSubscriptionRegistry(
            listedConnections: MCPSubscriptionVisibility.listedConnections,
            activeProjectScope: MCPAuthPolicy.defaultActiveProjectScope
        )
        let services = MCPToolServices(
            connectionBridge: MCPConnectionBridge(),
            authPolicy: MCPAuthPolicy()
        )
        let activityLedger = MCPClientActivityLedger()
        let legacyAdapter = MCPLegacyEraAdapter()
        let dispatcher = MCPProtocolDispatcher(
            handlers: MCPMethodRegistry.handlers(services: services, subscriptions: subscriptions),
            legacyAdapter: legacyAdapter,
            activityLedger: activityLedger,
            serverInfo: MCPMethodRegistry.serverInfo,
            rateLimiter: rateLimiter
        )

        return MCPServerComposition(
            tokenStore: tokenStore,
            rateLimiter: rateLimiter,
            authenticator: authenticator,
            services: services,
            activityLedger: activityLedger,
            subscriptions: subscriptions,
            subscriptionEvents: MCPSubscriptionEventSource(registry: subscriptions),
            legacyAdapter: legacyAdapter,
            dispatcher: dispatcher,
            transport: transport,
            socketPath: socketPath
        )
    }

    internal func start() async {
        subscriptionEvents.start()
        await legacyAdapter.startIdleSweep()
    }

    internal func teardown() async {
        subscriptionEvents.stop()
        await legacyAdapter.shutdown()
        await subscriptions.closeAll()
        await dispatcher.cancelAllInflight()
        await transport.stop()
    }
}
