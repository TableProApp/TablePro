//
//  AIChatViewModelMentionsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct AIChatViewModelMentionsTests {
    @Test("attach adds item to attachedContext")
    func attachAdds() {
        let vm = AIChatViewModel()
        let id = UUID()
        vm.attach(.table(connectionId: id, name: "Customer"))
        #expect(vm.attachedContext.count == 1)
    }

    @Test("attach is idempotent on stableKey")
    func attachDeduplicates() {
        let vm = AIChatViewModel()
        let id = UUID()
        vm.attach(.table(connectionId: id, name: "Customer"))
        vm.attach(.table(connectionId: id, name: "Customer"))
        #expect(vm.attachedContext.count == 1)
    }

    @Test("detach removes the matching item")
    func detachRemoves() {
        let vm = AIChatViewModel()
        let id = UUID()
        let item = ContextItem.table(connectionId: id, name: "Customer")
        vm.attach(item)
        vm.attach(.schema(connectionId: id))
        vm.detach(item)
        #expect(vm.attachedContext.count == 1)
        #expect(vm.attachedContext.first?.stableKey == "schema:\(id.uuidString)")
    }

    @Test("Sending with attachments embeds them as attachment blocks on the user turn")
    func sendMessageEmbedsAttachments() {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        vm.inputText = "What is this?"
        vm.attach(.currentQuery(text: "SELECT 1"))

        vm.sendMessage()

        let userTurn = vm.messages.first(where: { $0.role == .user })
        #expect(userTurn != nil)
        let attachmentBlocks = userTurn?.blocks.compactMap { block -> ContextItem? in
            if case .attachment(let item) = block.kind { return item }
            return nil
        }
        #expect(attachmentBlocks?.count == 1)
        #expect(vm.attachedContext.isEmpty)
    }

    @Test("Sending with currentQuery attachment resolves the query text on the wire")
    func currentQueryResolved() async {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        vm.inputText = "Explain"
        vm.attach(.currentQuery(text: "SELECT * FROM Customer"))

        vm.sendMessage()

        guard let userTurn = vm.messages.first(where: { $0.role == .user }) else {
            Issue.record("expected a user turn after sendMessage")
            return
        }
        let wire = await vm.resolveTurnForWire(userTurn)
        let prompt = wire.plainText
        #expect(prompt.contains("Explain"))
        #expect(prompt.contains("SELECT * FROM Customer"))
        #expect(prompt.contains("## Current Query"))
    }

    @Test("Sending with empty input is a no-op even when attachments are present")
    func emptyInputDoesNotSend() {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        vm.attach(.currentQuery(text: "SELECT 1"))
        vm.inputText = ""

        vm.sendMessage()

        #expect(vm.messages.isEmpty)
        #expect(vm.attachedContext.count == 1)
    }

    @Test("Stored user turn keeps typed text raw (not pre-resolved)")
    func storedTurnIsRaw() {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        vm.inputText = "Explain"
        vm.attach(.currentQuery(text: "SELECT * FROM Customer"))

        vm.sendMessage()

        let userTurn = vm.messages.first(where: { $0.role == .user })
        #expect(userTurn?.plainText == "Explain")
        #expect(userTurn?.blocks.contains(where: {
            if case .attachment = $0.kind { return true } else { return false }
        }) == true)
    }

    @Test("resolveTurnForWire expands attachments into the text block")
    func resolveTurnForWireExpands() async {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        let raw = ChatTurn(role: .user, blocks: [
            .text("Explain"),
            .attachment(.currentQuery(text: "SELECT * FROM Customer"))
        ])

        let wire = await vm.resolveTurnForWire(raw)

        #expect(wire.id == raw.id)
        #expect(wire.plainText.contains("Explain"))
        #expect(wire.plainText.contains("SELECT * FROM Customer"))
        #expect(wire.plainText.contains("## Current Query"))
    }

    @Test("editMessage restores typed text and attachments")
    func editMessageRecoversAttachments() {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        vm.inputText = "What is this?"
        let connectionId = vm.connection?.id ?? UUID()
        vm.attach(.table(connectionId: connectionId, name: "Customer"))
        vm.sendMessage()

        let userTurn = vm.messages.first(where: { $0.role == .user })
        #expect(userTurn != nil)

        guard let userTurn else { return }
        vm.editMessage(userTurn)

        #expect(vm.inputText == "What is this?")
        #expect(vm.attachedContext.count == 1)
        #expect(vm.attachedContext.first?.stableKey.hasPrefix("table:") == true)
    }

    @Test("An image stays on the wire beside a resolved attachment")
    func imageSurvivesAttachmentResolution() async throws {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        let bytes = Data([0x89, 0x50, 0x4E, 0x47])
        let filename = AIImageCache.shared.store(data: bytes, mediaType: "image/png")
        defer { AIImageCache.shared.delete(filename: filename) }
        let image = ChatImageInput(source: .cacheFile(filename: filename, mediaType: "image/png"))
        let turn = ChatTurn(role: .user, blocks: [
            .text("Explain"),
            .attachment(.currentQuery(text: "SELECT 1")),
            .image(image)
        ])

        let wire = await vm.resolveTurnForWire(turn)

        #expect(wire.blocks.map(\.kind).last == .image(image))
        #expect(wire.plainText.contains("## Current Query"))
        for (provider, body) in try Self.encodedByEveryImageProvider(wire) {
            #expect(body.contains(bytes.base64EncodedString()), "\(provider) left the image out")
            #expect(body.contains("SELECT 1"), "\(provider) left the attachment out")
        }
    }

    @Test("Editing a message brings its images back, and detaching one keeps the file its transcript shows")
    func editMessageRecoversImages() throws {
        let vm = AIChatViewModel()
        let filename = AIImageCache.shared.store(data: Data([0x89]), mediaType: "image/png")
        defer { AIImageCache.shared.delete(filename: filename) }
        let image = ChatImageInput(source: .cacheFile(filename: filename, mediaType: "image/png"))
        let turn = ChatTurn(role: .user, blocks: [.text("What is this?"), .image(image)])
        vm.messages = [turn]

        vm.editMessage(turn)
        #expect(vm.attachedImages == [image])

        vm.detachImage(at: 0)
        #expect(vm.attachedImages.isEmpty)
        #expect(AIImageCache.shared.read(filename: filename) != nil)
    }

    @Test("Editing a message deletes the file of an image that was only in the draft")
    func editMessageDropsDraftImages() {
        let vm = AIChatViewModel()
        let filename = AIImageCache.shared.store(data: Data([0x89]), mediaType: "image/png")
        defer { AIImageCache.shared.delete(filename: filename) }
        let turn = ChatTurn(role: .user, blocks: [.text("What is this?")])
        vm.messages = [turn]
        vm.attachImage(ChatImageInput(source: .cacheFile(filename: filename, mediaType: "image/png")))

        vm.editMessage(turn)

        #expect(vm.attachedImages.isEmpty)
        #expect(AIImageCache.shared.read(filename: filename) == nil)
    }

    @Test("A model that takes no images gets a note for an earlier picture, and keeps the one it is asked about")
    func earlierImagesAreWithheldFromATextOnlyModel() {
        let image = ChatImageInput(source: .cacheFile(filename: "sketch.png", mediaType: "image/png"))
        let earlier = ChatTurnWire(role: .user, blocks: [.text("What is this?"), .image(image)])
        let answer = ChatTurnWire(role: .assistant, blocks: [.text("A sketch")])
        let question = ChatTurnWire(role: .user, blocks: [.text("And this?"), .image(image)])
        let toolResult = ChatTurnWire(role: .user, blocks: [
            .toolResult(ToolResultBlock(toolUseId: "call", content: "3 rows", isError: false))
        ])

        let sent = AIChatViewModel.withholdingEarlierImages([earlier, answer, question, toolResult])

        #expect(sent[0].plainText.hasPrefix("What is this?"))
        #expect(sent[0].plainText.contains("An image was attached here"))
        #expect(!sent[0].blocks.contains { if case .image = $0.kind { true } else { false } })
        #expect(sent[2] == question)
        #expect(sent[3] == toolResult)
    }

    private static func encodedByEveryImageProvider(_ turn: ChatTurnWire) throws -> [(String, String)] {
        let openAI = OpenAICompatibleProvider(endpoint: "https://host/v1", apiKey: "key", providerType: .custom)
        let ollama = OpenAICompatibleProvider(endpoint: "http://localhost:11434", apiKey: nil, providerType: .ollama)
        let gemini = GeminiProvider(endpoint: "https://generativelanguage.googleapis.com", apiKey: "test")
        let encoded: [(String, Any)] = [
            ("Anthropic", try #require(try AnthropicProvider.encodeTurn(turn))),
            ("OpenAI Responses", try OpenAIResponsesProvider.encodeTurn(turn)),
            ("ChatGPT", try ChatGPTCodexProvider.requestBody(
                turns: [turn],
                options: ChatTransportOptions(model: "gpt-5.5"),
                stream: true
            )),
            ("OpenAI compatible", openAI.encodeTurn(turn)),
            ("Ollama", ollama.encodeTurn(turn)),
            ("Gemini", gemini.encodeContents(turns: [turn]))
        ]
        return try encoded.map { name, object in
            let data = try JSONSerialization.data(withJSONObject: object, options: .withoutEscapingSlashes)
            return (name, String(bytes: data, encoding: .utf8) ?? "")
        }
    }
}
