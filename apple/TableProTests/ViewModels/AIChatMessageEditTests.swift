import Foundation
@testable import TablePro
import Testing

@MainActor
struct AIChatMessageEditTests {
    private func conversation() -> (AIChatViewModel, [ChatTurn]) {
        let vm = AIChatViewModel()
        vm.connection = TestFixtures.makeConnection(type: .mysql)
        let turns = [
            ChatTurn(role: .user, blocks: [.text("First")]),
            ChatTurn(role: .assistant, blocks: [.text("One")]),
            ChatTurn(role: .user, blocks: [.text("Second")]),
            ChatTurn(role: .assistant, blocks: [.text("Two")])
        ]
        vm.messages = turns
        return (vm, turns)
    }

    @Test("Editing keeps every message until the new one is sent, and marks the replies it will replace")
    func editKeepsTheConversation() {
        let (vm, turns) = conversation()

        vm.editMessage(turns[0])

        #expect(vm.messages.map(\.id) == turns.map(\.id))
        #expect(vm.inputText == "First")
        #expect(turns.map(vm.isReplacedByEdit) == [false, true, true, true])
    }

    @Test("Cancelling an edit brings the draft back and changes no message")
    func cancelRestoresTheDraft() {
        let (vm, turns) = conversation()
        let filename = AIImageCache.shared.store(data: Data([0x89]), mediaType: "image/png")
        defer { AIImageCache.shared.delete(filename: filename) }
        let image = ChatImageInput(source: .cacheFile(filename: filename, mediaType: "image/png"))
        vm.inputText = "Half a question"
        vm.attachImage(image)

        vm.editMessage(turns[0])
        #expect(vm.attachedImages.isEmpty)
        vm.editMessage(turns[2])
        #expect(vm.inputText == "Second")
        vm.cancelMessageEdit()

        #expect(vm.messageEdit == nil)
        #expect(vm.inputText == "Half a question")
        #expect(vm.attachedImages == [image])
        #expect(AIImageCache.shared.read(filename: filename) != nil)
        #expect(vm.messages.map(\.id) == turns.map(\.id))
    }

    @Test("Sending the edit replaces the message and what followed it once, then the draft comes back")
    func sendReplaces() {
        let (vm, turns) = conversation()
        vm.inputText = "Half a question"
        vm.editMessage(turns[2])
        vm.inputText = "Second, reworded"

        vm.sendMessage()

        #expect(vm.messages.prefix(2).map(\.id) == turns.prefix(2).map(\.id))
        #expect(vm.messages.filter { $0.role == .user }.map(\.plainText) == ["First", "Second, reworded"])
        #expect(vm.messageEdit == nil)
        #expect(vm.inputText == "Half a question")
    }

    @Test("Sending a slash command from an edit replaces the message too")
    func slashCommandReplaces() {
        let (vm, turns) = conversation()
        vm.inputText = "Half a question"
        vm.editMessage(turns[2])
        vm.inputText = "/help"

        vm.sendMessage()

        #expect(vm.messages.prefix(2).map(\.id) == turns.prefix(2).map(\.id))
        #expect(vm.messages.dropFirst(2).map(\.plainText) == ["/help", AIChatViewModel.helpMarkdown])
        #expect(vm.messageEdit == nil)
        #expect(vm.inputText == "Half a question")
    }

    @Test("An image attached during an edit that is cancelled leaves no file behind")
    func cancelDropsImagesOfTheEdit() {
        let (vm, turns) = conversation()
        let filename = AIImageCache.shared.store(data: Data([0x89]), mediaType: "image/png")
        defer { AIImageCache.shared.delete(filename: filename) }
        vm.editMessage(turns[0])
        vm.attachImage(ChatImageInput(source: .cacheFile(filename: filename, mediaType: "image/png")))

        vm.cancelMessageEdit()

        #expect(AIImageCache.shared.read(filename: filename) == nil)
    }

    @Test("A new conversation ends the edit and keeps the draft")
    func newConversationEndsTheEdit() {
        let (vm, turns) = conversation()
        vm.inputText = "Half a question"
        vm.editMessage(turns[0])

        vm.startNewConversation()

        #expect(vm.messageEdit == nil)
        #expect(vm.inputText == "Half a question")
        #expect(vm.messages.isEmpty)
    }
}
