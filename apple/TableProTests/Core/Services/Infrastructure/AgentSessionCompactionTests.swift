//
//  AgentSessionCompactionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct AgentSessionCompactionTests {
    private func makeStore() -> AgentSessionStore {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("AgentSessionCompactionTests-\(UUID().uuidString)", isDirectory: true)
        return AgentSessionStore(directory: directory)
    }

    private static func record(
        connectionId: UUID,
        conversationId: UUID? = UUID(),
        lastActive seconds: TimeInterval
    ) -> AgentSessionRecord {
        AgentSessionRecord(
            id: UUID(),
            connectionId: connectionId,
            conversationId: conversationId,
            status: .stopped,
            title: "Earlier work",
            startedAt: Date(timeIntervalSince1970: 1_000),
            lastActiveAt: Date(timeIntervalSince1970: seconds)
        )
    }

    @Test("Each connection keeps only the session it last worked in")
    func keepsTheLatestPerConnection() {
        let first = UUID()
        let second = UUID()
        let older = Self.record(connectionId: first, lastActive: 2_000)
        let latest = Self.record(connectionId: first, lastActive: 5_000)
        let middle = Self.record(connectionId: first, lastActive: 3_000)
        let other = Self.record(connectionId: second, lastActive: 1_500)

        let compacted = AgentSessionRecord.compacted([older, latest, other, middle])

        #expect(compacted.map(\.id) == [latest.id, other.id])
    }

    @Test("Two sessions stamped in the same instant keep the one added last")
    func tieKeepsTheLastAdded() {
        let connectionId = UUID()
        let earlier = Self.record(connectionId: connectionId, lastActive: 2_000)
        let later = Self.record(connectionId: connectionId, lastActive: 2_000)

        #expect(AgentSessionRecord.compacted([earlier, later]).map(\.id) == [later.id])
    }

    @Test("Compacting a compacted list changes nothing")
    func compactionIsIdempotent() {
        let records = [
            Self.record(connectionId: UUID(), lastActive: 2_000),
            Self.record(connectionId: UUID(), lastActive: 3_000)
        ]

        #expect(AgentSessionRecord.compacted(records) == records)
        #expect(AgentSessionRecord.compacted(AgentSessionRecord.compacted(records)) == records)
    }

    @Test("A launch writes the compacted list back and restores one session per connection")
    func launchWritesTheCompactedList() {
        let store = makeStore()
        let connectionId = UUID()
        let kept = Self.record(connectionId: connectionId, lastActive: 9_000)
        store.save([
            Self.record(connectionId: connectionId, lastActive: 1_000),
            kept,
            Self.record(connectionId: connectionId, lastActive: 4_000)
        ])

        let registry = AgentSessionRegistry(store: store)

        #expect(registry.sessions(for: connectionId).map(\.id) == [kept.id])
        #expect(store.load().map(\.id) == [kept.id])
    }

    @Test("A launch with nothing to compact leaves the file alone")
    func launchWithoutDuplicatesWritesNothing() throws {
        let store = makeStore()
        let records = [Self.record(connectionId: UUID(), lastActive: 1_000)]
        store.save(records)
        let url = store.fileURL
        let before = try FileManager.default.attributesOfItem(atPath: url.path)[.modificationDate] as? Date

        _ = AgentSessionRegistry(store: store)

        let after = try FileManager.default.attributesOfItem(atPath: url.path)[.modificationDate] as? Date
        #expect(before == after)
        #expect(store.load() == records)
    }

    @Test("A dropped session's conversation stays in the connection's conversation history")
    func droppedConversationStaysListed() async throws {
        let connectionId = UUID()
        let storage = AIChatStorage.shared
        let conversation = AIConversation(
            title: "Earlier orders question",
            messages: [ChatTurnWire(role: .user, blocks: [ChatContentBlockWire(kind: .text("Which orders shipped late?"))])],
            connectionId: connectionId
        )
        await storage.save(conversation)
        defer { Task { await storage.delete(conversation.id) } }
        let store = makeStore()
        store.save([
            Self.record(connectionId: connectionId, conversationId: conversation.id, lastActive: 1_000),
            Self.record(connectionId: connectionId, lastActive: 8_000)
        ])

        _ = AgentSessionRegistry(store: store)

        #expect(store.load().count == 1)
        #expect(await storage.load(id: conversation.id) != nil)
        let listed = await storage.loadSummaries(connectionId: connectionId)
        #expect(listed.map(\.id).contains(conversation.id))
    }
}
