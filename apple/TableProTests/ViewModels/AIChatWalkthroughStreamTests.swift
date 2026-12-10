//
//  AIChatWalkthroughStreamTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct AIChatWalkthroughStreamTests {
    private final class ChunkedTransport: ChatTransport, @unchecked Sendable {
        private let events: [ChatStreamEvent]

        init(events: [ChatStreamEvent]) {
            self.events = events
        }

        func streamChat(turns: [ChatTurnWire], options: ChatTransportOptions) -> AsyncThrowingStream<ChatStreamEvent, Error> {
            AsyncThrowingStream { continuation in
                for event in events {
                    continuation.yield(event)
                }
                continuation.finish()
            }
        }

        func fetchAvailableModels() async throws -> [AIModelInfo] { [] }

        func testConnection() async throws -> Bool { true }
    }

    private static let reply = """
        The correlated subquery runs once per customer.

        \(WalkthroughEnvelopeParser.openFence)
        {"afterSQL": "SELECT c.id, MAX(o.created_at)\\nFROM customers c JOIN orders o ON o.customer_id = c.id\\nGROUP BY c.id",
         "steps": [{"title": "Join once", "why": "Reads orders once.", "importance": "critical", "changeType": "modification"}]}
        \(WalkthroughEnvelopeParser.closeFence)
        """

    private static func chunks(of text: String, size: Int) -> [ChatStreamEvent] {
        var events: [ChatStreamEvent] = []
        var rest = Substring(text)
        while !rest.isEmpty {
            events.append(.textDelta(String(rest.prefix(size))))
            rest = rest.dropFirst(size)
        }
        return events
    }

    @Test("A walkthrough streamed in small chunks leaves only the prose and the walkthrough", arguments: [1, 7, 60, 4_096])
    func envelopeIsStrippedUnderAChunkedStream(chunkSize: Int) async throws {
        let viewModel = AIChatViewModel()
        viewModel.pendingWalkthroughBeforeSQL = "SELECT c.id, (SELECT MAX(created_at) FROM orders o WHERE o.customer_id = c.id) FROM customers c"
        let assistant = ChatTurn(role: .assistant, blocks: [], modelId: "test-model", providerId: nil)
        viewModel.messages.append(assistant)
        viewModel.streamingState = .streaming(assistantID: assistant.id)

        viewModel.runStream(
            chatMessages: [],
            promptContext: nil,
            resolved: AIProviderFactory.ResolvedProvider(
                provider: ChunkedTransport(events: Self.chunks(of: Self.reply, size: chunkSize)),
                model: "test-model",
                config: AIProviderConfig(name: "Test", type: .claude)
            ),
            assistantID: assistant.id,
            settings: AISettings(enabled: true, includeSchema: false, includeCurrentQuery: false, includeQueryResults: false, chatMode: .ask),
            includeWalkthroughDirective: true,
            registry: ChatToolRegistry()
        )
        await viewModel.streamingTask?.value

        #expect(!assistant.plainText.contains(WalkthroughEnvelopeParser.openFence))
        #expect(!assistant.plainText.contains("afterSQL"))
        #expect(assistant.plainText.trimmingCharacters(in: .whitespacesAndNewlines) == "The correlated subquery runs once per customer.")
        let walkthrough = assistant.blocks.compactMap { block -> SqlWalkthroughBlock? in
            if case .sqlWalkthrough(let value) = block.kind { return value }
            return nil
        }
        #expect(walkthrough.count == 1)
        #expect(walkthrough.first?.envelope.steps.first?.title == "Join once")
        #expect(assistant.blocks.allSatisfy { !$0.isStreaming })
    }

    @Test("Stop marks a reply that had started, so it does not end mid-word with nothing said")
    func stopMarksTheReply() {
        let viewModel = AIChatViewModel()
        let assistant = ChatTurn(role: .assistant, blocks: [.text("The orders table keeps one ro", isStreaming: true)])
        viewModel.messages.append(assistant)
        viewModel.streamingState = .streaming(assistantID: assistant.id)

        viewModel.cancelStream()

        #expect(assistant.outputLimit == .stopped)
        #expect(viewModel.messages.contains { $0 === assistant })
    }

    @Test("A reply stopped before any text leaves nothing behind to mark")
    func stopBeforeTextRemovesTheReply() {
        let viewModel = AIChatViewModel()
        let assistant = ChatTurn(role: .assistant, blocks: [])
        viewModel.messages.append(assistant)
        viewModel.streamingState = .streaming(assistantID: assistant.id)

        viewModel.cancelStream()

        #expect(!viewModel.messages.contains { $0 === assistant })
    }

    @Test("The stopped note survives a save and a load")
    func stoppedNoteRoundTrips() throws {
        let turn = ChatTurn(role: .assistant, blocks: [.text("Partial")], outputLimit: .stopped)
        let data = try JSONEncoder().encode(turn.wireSnapshot)
        let decoded = try JSONDecoder().decode(ChatTurnWire.self, from: data)
        #expect(decoded.outputLimit == .stopped)
    }
}
