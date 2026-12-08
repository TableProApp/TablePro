//
//  AssistantHistoryPickTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

extension GlobalStateSuites {
    @Suite(.appSettings {
        $0.ai.enabled = true
        $0.ai.chatMode = .agent
    })
    @MainActor
    struct AssistantHistoryPickTests {
        private static func turns(count: Int) -> [ChatTurn] {
            (0..<count).map { offset in
                ChatTurn(role: offset.isMultiple(of: 2) ? .user : .assistant, blocks: [.text("Turn \(offset)")])
            }
        }

        private static func makeRegistry(services: AppServices) -> AgentSessionRegistry {
            let directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("AssistantHistoryPickTests-\(UUID().uuidString)", isDirectory: true)
            return AgentSessionRegistry(store: AgentSessionStore(directory: directory), services: services)
        }

        // Showing the holder without the activation path left a released one with an empty transcript.
        @Test("A history pick shows the holding session with its transcript read back")
        func historyPickRestoresTheTranscript() async throws {
            let connection = TestFixtures.makeConnection(type: .postgresql)
            let fixture = await AIChatSchemaFixture.loaded(connection: connection, names: ["orders"])
            let registry = Self.makeRegistry(services: fixture.services)
            let held = registry.startSession(for: connection.id)
            let viewModel = held.viewModel
            viewModel.connection = connection
            viewModel.messages = Self.turns(count: 2)
            viewModel.persistCurrentConversation()
            let conversationId = try #require(viewModel.activeConversationID)
            registry.startSession(for: connection.id)
            registry.stopSessions(for: connection.id)
            #expect(viewModel.messages.isEmpty)
            AppSettingsManager.shared.ai.chatMode = .ask
            let state = AssistantState(connectionId: connection.id, registry: registry)

            let shown = try #require(state.present(sessionId: held.id, connection: connection))
            await shown.transcriptLoad?.value

            #expect(shown === viewModel)
            #expect(registry.currentSession(for: connection.id) === held)
            #expect(held.status == .ready)
            let texts = viewModel.messages.map { $0.plainText }
            #expect(texts == ["Turn 0", "Turn 1"])
            #expect(viewModel.permission == .ask)
            registry.removeSessions(for: connection.id)
            await AIChatStorage.shared.delete(conversationId)
        }

        // A long transcript stays in memory through a release, so no restore runs to cap its level.
        @Test("A history pick of a transcript kept in memory is capped at the level chosen now")
        func historyPickCapsAKeptTranscript() async throws {
            let connection = TestFixtures.makeConnection(type: .postgresql)
            let fixture = await AIChatSchemaFixture.loaded(connection: connection, names: ["orders"])
            let registry = Self.makeRegistry(services: fixture.services)
            let held = registry.startSession(for: connection.id)
            let viewModel = held.viewModel
            viewModel.connection = connection
            viewModel.messages = Self.turns(count: AIChatStorage.turnsKeptWhenTrimmed + 2)
            viewModel.persistCurrentConversation()
            let conversationId = try #require(viewModel.activeConversationID)
            registry.startSession(for: connection.id)
            registry.stopSessions(for: connection.id)
            #expect(viewModel.permission == .agent)
            #expect(!viewModel.messages.isEmpty)
            AppSettingsManager.shared.ai.chatMode = .edit
            let state = AssistantState(connectionId: connection.id, registry: registry)

            _ = try #require(state.present(sessionId: held.id, connection: connection))

            #expect(viewModel.permission == .edit)
            registry.removeSessions(for: connection.id)
            await AIChatStorage.shared.delete(conversationId)
        }
    }
}
