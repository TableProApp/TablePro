import AppKit
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct MessageAlertRequestTests {
    private func result(_ role: AlertKind.Role, withdrawn: Bool = false) -> AlertResult {
        AlertResult(role: role, suppressed: false, withdrawn: withdrawn)
    }

    @Test("A question rebuilt on every read is still the same question, and other words are another one")
    func identity() {
        let ask = { (name: String) in MessageAlertRequest.command("Delete “\(name)”?", verb: "Delete") {} }
        let first = ask("Billing")
        let rebuilt = ask("Billing")
        #expect(rebuilt.id == first.id)
        #expect(ask("Orders").id != first.id)
        #expect(MessageAlertRequest.command("Delete?", verb: "Delete", id: "own") {}.id == "own")
    }

    @Test("Only the verb confirms: Cancel and a question that was taken back do nothing")
    func onlyTheVerbConfirms() {
        var confirmed = 0
        let request = MessageAlertRequest.command("Delete “Billing”?", verb: "Delete") { confirmed += 1 }
        request.respond(result(.cancel))
        request.respond(result(.cancel, withdrawn: true))
        #expect(confirmed == 0)
        request.respond(result(.answer(0)))
        #expect(confirmed == 1)
    }

    @Test("An outcome to read is informational, with OK alone")
    func acknowledgement() {
        let content = MessageAlertRequest.acknowledgement("Imported 1 Theme", message: "").content
        #expect(content?.kind == .acknowledge())
        #expect(content?.style == .informational)
    }

    @Test("The debugger's question is a command: the plugin's verb on Return, Cancel on Escape")
    func debuggerPreparation() {
        let content = RoutineDebugPreparationPrompt.content(for: PluginDebugPreparation(
            message: "Compile “PAY” for Debugging?",
            informativeText: "It is recompiled.",
            actionTitle: "Compile",
            statements: []
        ))
        #expect(content.title == "Compile “PAY” for Debugging?")
        #expect(content.kind == .command("Compile"))
        #expect(content.style == .informational)
    }
}
