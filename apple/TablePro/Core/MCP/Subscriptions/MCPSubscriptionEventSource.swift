import Combine
import Foundation
import os
import TableProMCP

@MainActor
public final class MCPSubscriptionEventSource {
    private var schemaObservation: AnyCancellable?
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "MCP.Subscriptions")

    private weak var registry: MCPSubscriptionRegistry?
    private let appEvents: AppEvents
    private let projectScopeChanged: AnyPublisher<Void, Never>
    private var listObservation: AnyCancellable?
    private var schemaGenerations: [UUID: Int] = [:]
    private var observationGeneration = 0
    private var isObserving = false

    init(
        registry: MCPSubscriptionRegistry,
        appEvents: AppEvents = .shared,
        projectScopeChanged: AnyPublisher<Void, Never> = ConnectionScope.shared.scopedSetChanged
    ) {
        self.registry = registry
        self.appEvents = appEvents
        self.projectScopeChanged = projectScopeChanged
    }

    public func start() {
        guard !isObserving else { return }
        isObserving = true
        schemaGenerations = SchemaService.shared.generations

        // Everything that decides which connections `resources/list` names. The registry compares what each client
        // was last told, so an event that changed nothing sends nothing.
        listObservation = appEvents.connectionStatusChanged.map { _ in () }
            .merge(
                with: appEvents.connectionUpdated.map { _ in () },
                appEvents.aiSettingsChanged,
                projectScopeChanged
            )
            .receive(on: RunLoop.main)
            .sink { [weak self] in self?.publish(.resourcesListChanged) }

        armSchemaObservation()
        Self.logger.debug("Subscription event source started")
    }

    public func stop() {
        guard isObserving else { return }
        isObserving = false
        observationGeneration &+= 1
        listObservation = nil
        schemaGenerations = [:]
        Self.logger.debug("Subscription event source stopped")
    }

    private func armSchemaObservation() {
        guard isObserving else { return }
        observationGeneration &+= 1
        let generation = observationGeneration
        schemaObservation = SchemaService.shared.onMainActorChange { [weak self] in
            guard let self, self.isObserving, generation == self.observationGeneration else { return }
            self.publishSchemaUpdates()
        }
    }

    private func publishSchemaUpdates() {
        let service = SchemaService.shared
        let current = service.generations
        defer { schemaGenerations = current }
        for (connectionId, generation) in current {
            guard schemaGenerations[connectionId] != generation else { continue }
            guard service.hasLoadedContent(for: connectionId) else { continue }
            guard !service.isRefreshing(connectionId: connectionId) else { continue }
            publish(.resourceUpdated(uri: ResourcesUriRoute.schemaUri(connectionId: connectionId)))
        }
    }

    private func publish(_ event: MCPSubscriptionEvent) {
        guard let registry else { return }
        Task { await registry.publish(event) }
    }
}
