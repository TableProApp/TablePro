//
//  AssistantSafeModeFloorTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

extension GlobalStateSuites {
    @Suite(.appSettings {
        $0.ai.enabled = true
        $0.ai.chatMode = .ask
    })
    @MainActor
    struct AssistantSafeModeFloorTests {
        private final class FloorChanges {
            var connectionIds: [UUID] = []
        }

        private func makeRegistry(recording changes: FloorChanges) -> AgentSessionRegistry {
            let directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("AssistantSafeModeFloorTests-\(UUID().uuidString)", isDirectory: true)
            return AgentSessionRegistry(
                store: AgentSessionStore(directory: directory),
                onFloorChange: { changes.connectionIds.append($0) }
            )
        }

        @Test("A Schema Only conversation holds no floor")
        func schemaOnlyHoldsNoFloor() throws {
            let registry = makeRegistry(recording: FloorChanges())
            let connectionId = UUID()
            let session = try #require(registry.resolveSession(for: connectionId, startingIfNeeded: true))

            #expect(session.viewModel.permission == .ask)
            #expect(!AgentModeSafeModeFloor.isActive(for: connectionId, registry: registry))
        }

        @Test("A conversation that can run queries holds the floor on its connection only", arguments: [
            AIChatMode.edit, .agent
        ])
        func runsQueriesHoldsTheFloor(level: AIChatMode) throws {
            let registry = makeRegistry(recording: FloorChanges())
            let connectionId = UUID()
            let session = try #require(registry.resolveSession(for: connectionId, startingIfNeeded: true))

            session.viewModel.setPermission(level)
            defer { session.viewModel.setPermission(.ask) }

            #expect(AgentModeSafeModeFloor.isActive(for: connectionId, registry: registry))
            #expect(!AgentModeSafeModeFloor.isActive(for: UUID(), registry: registry))
        }

        @Test("Raising and lowering the level tells the connection's floor each time")
        func levelChangesReachTheFloor() async throws {
            let changes = FloorChanges()
            let registry = makeRegistry(recording: changes)
            let connectionId = UUID()
            let session = try #require(registry.resolveSession(for: connectionId, startingIfNeeded: true))

            session.viewModel.setPermission(.edit)
            try await waitUntil { changes.connectionIds == [connectionId] }

            session.viewModel.setPermission(.agent)
            session.viewModel.setPermission(.ask)
            try await waitUntil { changes.connectionIds == [connectionId, connectionId] }
            #expect(!AgentModeSafeModeFloor.isActive(for: connectionId, registry: registry))
        }

        @Test("Closing the connection's conversations lets the floor go")
        func stoppingReleasesTheFloor() async throws {
            let changes = FloorChanges()
            let registry = makeRegistry(recording: changes)
            let connectionId = UUID()
            let session = try #require(registry.resolveSession(for: connectionId, startingIfNeeded: true))
            session.viewModel.setPermission(.edit)
            defer { session.viewModel.setPermission(.ask) }
            try await waitUntil { changes.connectionIds.count == 1 }

            registry.stopSessions(for: connectionId)

            #expect(!AgentModeSafeModeFloor.isActive(for: connectionId, registry: registry))
            try await waitUntil { changes.connectionIds.count == 2 }
        }

        // A failed session is ended, so it used to be left holding its level after its window closed.
        @Test("A failed conversation lets the floor go once its window closes")
        func failedSessionReleasesTheFloor() async throws {
            let changes = FloorChanges()
            let registry = makeRegistry(recording: changes)
            let connectionId = UUID()
            let session = try #require(registry.resolveSession(for: connectionId, startingIfNeeded: true))
            session.viewModel.setPermission(.edit)
            defer { session.viewModel.setPermission(.ask) }
            try await waitUntil { changes.connectionIds.count == 1 }
            session.mark(.failed)

            registry.stopSessions(for: connectionId)

            #expect(session.status == .stopped)
            #expect(!AgentModeSafeModeFloor.isActive(for: connectionId, registry: registry))
        }

        @Test("A stored conversation nobody opened holds no floor, whatever level it last ran at")
        func storedSessionHoldsNoFloor() {
            let directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("AssistantSafeModeFloorTests-\(UUID().uuidString)", isDirectory: true)
            let store = AgentSessionStore(directory: directory)
            let connectionId = UUID()
            store.save([
                AgentSessionRecord(
                    id: UUID(),
                    connectionId: connectionId,
                    conversationId: UUID(),
                    status: .stopped,
                    title: "Earlier work",
                    startedAt: Date(timeIntervalSince1970: 1_000),
                    lastActiveAt: Date(timeIntervalSince1970: 2_000)
                )
            ])
            let registry = AgentSessionRegistry(store: store, onFloorChange: { _ in })

            #expect(!AgentModeSafeModeFloor.isActive(for: connectionId, registry: registry))
        }

        @Test("The floor's explanation names the Assistant, not a mode that is gone")
        func explanationNamesTheAssistant() {
            let floor = SafeModeFloor(level: .alert, reason: .agentMode)

            #expect(floor.explanation.contains("Assistant"))
            #expect(!floor.explanation.contains("Agent mode"))
        }
    }
}
