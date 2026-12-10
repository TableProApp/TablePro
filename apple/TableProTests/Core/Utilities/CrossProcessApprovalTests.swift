import AppKit
import SwiftUI
import Testing

@testable import TablePro

@MainActor
struct CrossProcessApprovalTests {
    private func window<Value: Sendable>(
        hosting rootView: some View,
        gate: ModalDecisionGate<Value>
    ) -> ModalDecisionWindow {
        let host = NSHostingController(rootView: rootView)
        let window = AlertHelper.decisionWindow(
            hosting: host,
            title: "Approval",
            styleMask: [.titled, .closable],
            gate: gate
        )
        host.view.layoutSubtreeIfNeeded()
        return window
    }

    private func press(_ characters: String, keyCode: UInt16, in window: NSWindow) throws -> Bool {
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            characters: characters,
            charactersIgnoringModifiers: characters,
            isARepeat: false,
            keyCode: keyCode
        ))
        return window.performKeyEquivalent(with: event)
    }

    private static let request = MCPApprovalRequest(
        connectionName: "prod",
        databaseType: "PostgreSQL",
        clientLabel: "Cursor",
        memory: .thisRequestOnly
    )

    // W20 changed on purpose: the request is an NSAlert with no default button, so Return answers nothing.
    @Test("No button of the MCP access request takes Return, and Don't Allow takes Escape")
    func accessRequestKeys() throws {
        let alert = MCPApprovalAlertPresenter.makeAlert(for: Self.request)
        #expect(alert.buttons.map(\.title) == ["Allow", "Don’t Allow"])
        #expect(alert.buttons.allSatisfy { $0.keyEquivalent != "\r" })
        #expect(alert.buttons[1].keyEquivalent == "\u{1B}")
        #expect(alert.buttons[0].hasDestructiveAction == false)
        #expect(MCPApprovalAlertPresenter.kind.role(for: .alertSecondButtonReturn) == .cancel)
        #expect(MCPApprovalAlertPresenter.kind.role(for: .abort) == .cancel)
    }

    @Test("The access request names the client and the connection")
    func accessRequestTitle() {
        #expect(MCPApprovalAlertPresenter.title(for: Self.request) == "Allow “Cursor” to Access “prod”?")
    }

    @Test("Return denies a pairing request")
    func returnDeniesPairing() async throws {
        let gate = ModalDecisionGate<PairingApproval>.pairing()
        let redirect = try #require(URL(string: "http://127.0.0.1:51888/callback"))
        let sheet = PairingApprovalSheet(
            request: PairingRequest(
                clientName: "Launcher",
                challenge: "YWJjZGVmZ2hpamtsbW5vcHFyc3R1dnd4eXoxMjM0NTY",
                redirectURL: redirect,
                requestedScopes: nil,
                requestedConnectionIds: nil
            ),
            codeExpiresAt: Date(timeIntervalSinceNow: 300),
            allowsHiddenConnectionListing: false,
            onComplete: { gate.deliver($0) }
        )
        let window = window(hosting: sheet, gate: gate)

        #expect(try press("\r", keyCode: 36, in: window))
        await #expect(throws: DatabaseAccessError.self) {
            _ = try await gate.value()
        }
    }

    private final class Decisions {
        var answers: [Bool] = []
    }

    private func linkApproval(gate: ModalDecisionGate<Bool>, decisions: Decisions) -> QueryLinkApprovalView {
        QueryLinkApprovalView(connectionName: "prod", sql: "SELECT * FROM orders", databaseType: .mysql) {
            decisions.answers.append($0)
            gate.deliver(.success($0))
        }
    }

    @Test("Return never opens a query from a link")
    func returnNeverOpensALinkedQuery() throws {
        let gate = ModalDecisionGate<Bool>.confirmation()
        let decisions = Decisions()
        let window = window(hosting: linkApproval(gate: gate, decisions: decisions), gate: gate)

        _ = try press("\r", keyCode: 36, in: window)

        #expect(decisions.answers.isEmpty)
    }

    @Test("Escape cancels a query from a link")
    func escapeCancelsALinkedQuery() async throws {
        let gate = ModalDecisionGate<Bool>.confirmation()
        let window = window(hosting: linkApproval(gate: gate, decisions: Decisions()), gate: gate)

        window.cancelOperation(nil)

        #expect(try await gate.value() == false)
    }

    @Test("The link prompt is sized by its query, not the screen")
    func linkApprovalHasABoundedHeight() {
        let gate = ModalDecisionGate<Bool>.confirmation()
        let host = NSHostingController(rootView: linkApproval(gate: gate, decisions: Decisions()))
        host.sizingOptions = []
        let size = host.sizeThatFits(in: NSSize(width: QueryLinkApprovalView.width, height: .greatestFiniteMagnitude))
        #expect(size.height.isFinite)
        #expect(size.height < 600)
    }

    @Test("A client name of any length leaves the connection it asks for on screen")
    func longClientNameKeepsTheConnectionVisible() {
        let title = MCPApprovalAlertPresenter.title(for: MCPApprovalRequest(
            connectionName: "prod",
            databaseType: "PostgreSQL",
            clientLabel: String(repeating: "x", count: 5_000),
            memory: .untilRevoked
        ))

        #expect(title.hasSuffix("to Access “prod”?"))
        #expect(title.count < MCPApprovalAlertPresenter.maximumClientLabelLength + 40)
    }
}
