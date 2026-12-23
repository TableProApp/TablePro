import Foundation
import os
import TableProMCP

public enum MCPSubscriptionEvent: Sendable, Equatable {
    case toolsListChanged
    case promptsListChanged
    case resourcesListChanged
    case resourceUpdated(uri: String)
}

public enum MCPSubscriptionNotification {
    public static let acknowledged = "notifications/subscriptions/acknowledged"
    public static let toolsListChanged = "notifications/tools/list_changed"
    public static let promptsListChanged = "notifications/prompts/list_changed"
    public static let resourcesListChanged = "notifications/resources/list_changed"
    public static let resourceUpdated = "notifications/resources/updated"

    public static func message(
        method: String,
        subscriptionId: MCPSubscriptionId,
        params: [String: JsonValue] = [:]
    ) -> JsonRpcMessage {
        var fields = params
        fields["_meta"] = .object([MCPMetaKeys.subscriptionId: subscriptionId.asJsonValue])
        return .notification(JsonRpcNotification(method: method, params: .object(fields)))
    }

    public static func acknowledgment(
        subscriptionId: MCPSubscriptionId,
        filter: MCPSubscriptionFilter
    ) -> JsonRpcMessage {
        message(
            method: acknowledged,
            subscriptionId: subscriptionId,
            params: ["notifications": filter.asJsonValue]
        )
    }
}

// One open `subscriptions/listen` request. Clients pick their own request ids, and two of them can share a token, so
// only the stream itself tells their subscriptions apart.
public struct MCPSubscriptionStream: Sendable, Hashable {
    public let subscriptionId: MCPSubscriptionId
    private let streamId = UUID()

    public init(subscriptionId: MCPSubscriptionId) {
        self.subscriptionId = subscriptionId
    }
}

// What a client reads about an open connection in `resources/list`: the titles there carry its name.
struct MCPListedConnection: Sendable, Hashable {
    let id: UUID
    let name: String
}

public actor MCPSubscriptionRegistry {
    typealias ListedConnectionsProvider = @Sendable () async -> Set<MCPListedConnection>

    private struct Entry {
        let filter: MCPSubscriptionFilter
        let responder: MCPResponder
        let principal: MCPPrincipal
        var visibleConnections: Set<MCPListedConnection>

        // No request comes in on an open stream, so nothing else would notice that its token has expired.
        func hasEnded() async -> Bool {
            if let expiresAt = principal.metadata.expiresAt, expiresAt <= Date.now { return true }
            return await responder.clientDisconnected()
        }
    }

    private struct Visibility {
        let listed: Set<MCPListedConnection>
        let activeProject: Set<UUID>?

        func connections(for principal: MCPPrincipal) -> Set<MCPListedConnection> {
            listed.filter { connection in
                guard principal.connectionAccess.allows(connection.id) else { return false }
                guard principal.followsActiveProject, let activeProject else { return true }
                return activeProject.contains(connection.id)
            }
        }
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "MCP.Subscriptions")
    private static let livenessSweepInterval: Duration = .seconds(15)

    private let listedConnections: ListedConnectionsProvider
    private let activeProjectScope: MCPActiveProjectScopeProvider
    private var entries: [MCPSubscriptionStream: Entry] = [:]
    private var closureWaiters: [MCPSubscriptionStream: [CheckedContinuation<Void, Never>]] = [:]
    private var livenessTask: Task<Void, Never>?

    init(
        listedConnections: @escaping ListedConnectionsProvider,
        activeProjectScope: @escaping MCPActiveProjectScopeProvider
    ) {
        self.listedConnections = listedConnections
        self.activeProjectScope = activeProjectScope
    }

    public var count: Int {
        entries.count
    }

    @discardableResult
    public func open(
        _ stream: MCPSubscriptionStream,
        filter: MCPSubscriptionFilter,
        responder: MCPResponder,
        principal: MCPPrincipal
    ) async -> MCPSubscriptionFilter {
        let honoured = filter.honoured(for: principal)
        entries[stream] = Entry(
            filter: honoured,
            responder: responder,
            principal: principal,
            visibleConnections: await currentVisibility().connections(for: principal)
        )
        startLivenessSweep()
        Self.logger.debug("Subscription opened id=\(stream.subscriptionId.description, privacy: .public)")
        return honoured
    }

    public func close(_ stream: MCPSubscriptionStream) async {
        finish(stream)
    }

    public func closeAll() async {
        for stream in Array(entries.keys) {
            finish(stream)
        }
    }

    public func awaitClosure(_ stream: MCPSubscriptionStream) async {
        await withCheckedContinuation { continuation in
            guard entries[stream] != nil else {
                continuation.resume()
                return
            }
            closureWaiters[stream, default: []].append(continuation)
        }
    }

    public func publish(_ event: MCPSubscriptionEvent) async {
        guard !entries.isEmpty else { return }
        switch event {
        case .toolsListChanged:
            await deliverListChanged(method: MCPSubscriptionNotification.toolsListChanged) { $0.toolsListChanged }
        case .promptsListChanged:
            await deliverListChanged(method: MCPSubscriptionNotification.promptsListChanged) { $0.promptsListChanged }
        case .resourcesListChanged:
            await deliverResourcesListChanged()
        case .resourceUpdated(let uri):
            await deliverResourceUpdated(uri: uri)
        }
    }

    private func deliverListChanged(
        method: String,
        matches: (MCPSubscriptionFilter) -> Bool
    ) async {
        for (stream, entry) in entries.filter({ matches($0.value.filter) }) {
            await emit(stream: stream, entry: entry, method: method, params: [:])
        }
    }

    private func deliverResourcesListChanged() async {
        let visibility = await currentVisibility()
        for (stream, entry) in entries.filter({ $0.value.filter.resourcesListChanged }) {
            let visible = visibility.connections(for: entry.principal)
            guard visible != entry.visibleConnections else { continue }
            entries[stream]?.visibleConnections = visible
            await emit(
                stream: stream,
                entry: entry,
                method: MCPSubscriptionNotification.resourcesListChanged,
                params: [:]
            )
        }
    }

    private func deliverResourceUpdated(uri: String) async {
        guard let resource = MCPSubscribableResource(uri: uri) else {
            Self.logger.debug("Dropping update for unsubscribable resource")
            return
        }
        /// Leaves out Blocked connections and those hidden from AI, whose ids a display listing hands out.
        let visibility = await currentVisibility()
        let canonical = resource.uri
        for (stream, entry) in entries.filter({ $0.value.filter.includes(resourceUri: canonical) }) {
            guard visibility.connections(for: entry.principal).contains(where: { $0.id == resource.connectionId })
            else { continue }
            await emit(
                stream: stream,
                entry: entry,
                method: MCPSubscriptionNotification.resourceUpdated,
                params: ["uri": .string(canonical)]
            )
        }
    }

    private func emit(
        stream: MCPSubscriptionStream,
        entry: Entry,
        method: String,
        params: [String: JsonValue]
    ) async {
        guard entries[stream] != nil else { return }
        guard await !entry.hasEnded() else {
            finish(stream)
            return
        }
        await entry.responder.emit(
            MCPSubscriptionNotification.message(
                method: method,
                subscriptionId: stream.subscriptionId,
                params: params
            )
        )
    }

    private func currentVisibility() async -> Visibility {
        Visibility(listed: await listedConnections(), activeProject: await activeProjectScope())
    }

    private func finish(_ stream: MCPSubscriptionStream) {
        guard entries.removeValue(forKey: stream) != nil else { return }
        let waiters = closureWaiters.removeValue(forKey: stream) ?? []
        for waiter in waiters {
            waiter.resume()
        }
        if entries.isEmpty {
            stopLivenessSweep()
        }
        Self.logger.debug("Subscription closed id=\(stream.subscriptionId.description, privacy: .public)")
    }

    private func startLivenessSweep() {
        guard livenessTask == nil else { return }
        livenessTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.livenessSweepInterval)
                guard !Task.isCancelled, let self else { return }
                await self.closeEnded()
            }
        }
    }

    private func stopLivenessSweep() {
        livenessTask?.cancel()
        livenessTask = nil
    }

    private func closeEnded() async {
        let snapshot = entries
        for (stream, entry) in snapshot {
            guard await entry.hasEnded() else { continue }
            finish(stream)
        }
    }
}

enum MCPSubscriptionVisibility {
    static let listedConnections: MCPSubscriptionRegistry.ListedConnectionsProvider = {
        let listings = await MainActor.run { ExternalConnectionDirectory.listings() }
        return listed(listings)
    }

    // The directory already leaves out Blocked connections.
    static func listed(_ listings: [ExternalConnectionListing]) -> Set<MCPListedConnection> {
        Set(
            listings
                .filter { $0.isConnected && $0.aiPolicy != .never }
                .map { MCPListedConnection(id: $0.id, name: $0.name) }
        )
    }
}
