//
//  ConnectConsentTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProPluginKit
@testable import TableProSSHConfig
import Testing

@MainActor
private final class ConsentSpy: PreConnectScriptAsking {
    // The answers the one sheet gives in turn; the last one repeats.
    var sheetAnswers: [ConsentAnswer] = [.approved]
    var onSheet: () -> Void = {}
    private(set) var sheets: [ConnectConsentRequest] = []
    private(set) var askedAlone: [ConnectConsentKind] = []
    var answerAlone = ConsentAnswer.declined

    func sheet(_ request: ConnectConsentRequest) -> ConsentAnswer {
        sheets.append(request)
        onSheet()
        return sheetAnswers.count > 1 ? sheetAnswers.removeFirst() : sheetAnswers[0]
    }

    func alone(_ kind: ConnectConsentKind) -> ConsentAnswer {
        askedAlone.append(kind)
        return answerAlone
    }

    func ask(connectionName: String, script: String, postDisconnectScript: String?) async -> ConsentAnswer {
        alone(.preConnectScript)
    }
}

@MainActor
struct ConnectConsentTests {
    private let suite: EphemeralDefaults
    private let localCredentials: ConnectionApprovalStore
    private let envVars: ConnectionApprovalStore
    private let extensionApprovals: LoadableExtensionApprovalStore
    private let spy = ConsentSpy()
    private let manager: DatabaseManager

    private static let vec = LoadableExtension(path: "/opt/homebrew/lib/vec0.dylib")

    init() throws {
        suite = try EphemeralDefaults()
        localCredentials = ConnectionApprovalStore(kind: .localCredentials, defaults: suite.defaults, savedConnections: { [] })
        envVars = ConnectionApprovalStore(kind: .envVarReferences, defaults: suite.defaults, savedConnections: { [] })
        extensionApprovals = LoadableExtensionApprovalStore(defaults: suite.defaults)
        manager = DatabaseManager(
            preConnectScriptConsent: PreConnectScriptConsent(asker: spy),
            envVarReferenceConsent: EnvVarReferenceConsent(
                approvals: envVars,
                isFeatureAvailable: { true },
                ask: { [spy] _ in spy.alone(.envVarReferences) }
            ),
            localCredentialConsent: LocalCredentialConsent(
                approvals: localCredentials,
                ask: { [spy] _ in spy.alone(.localCredential) },
                sshDocument: { SSHConfigParser.parseDocumentContent("") }
            )
        )
    }

    // A teammate's row that asks for everything at once: a file here, a variable, a script and an extension.
    private func askingForEverything() -> DatabaseConnection {
        var connection = DatabaseConnection(
            name: "Orders",
            database: "/data/${ORDERS_DB}.sqlite",
            type: .sqlite,
            additionalFields: [LoadableExtensionList.fieldId: LoadableExtensionList.encode([Self.vec])]
        )
        connection.origin = .teamLibrary
        connection.preConnectScript = "op signin"
        connection.postDisconnectScript = "vpn down"
        return connection
    }

    private func declined(_ connection: DatabaseConnection) async -> ConnectConsentKind? {
        await ConnectConsent.declined(
            for: connection,
            manager: manager,
            extensionApprovals: extensionApprovals,
            askTogether: { [spy] request in spy.sheet(request) }
        )
    }

    private func expectNothingApproved(_ connection: DatabaseConnection) async {
        #expect(await manager.localCredentialConsent.pending(connection) != nil)
        #expect(manager.envVarReferenceConsent.pending(connection) != nil)
        #expect(!LoadableExtensionGate.pendingApproval(for: connection, approvals: extensionApprovals).isEmpty)
        await #expect(throws: PreConnectScriptConsentError.needsPerson) {
            try await manager.preConnectScriptConsent.authorize(connection, trigger: .background)
        }
    }

    @Test("A connection that asks for several things asks once, and Allow and Connect answers all of them")
    func severalThingsAskOnce() async throws {
        let connection = askingForEverything()

        #expect(await declined(connection) == nil)

        #expect(spy.sheets.map(\.kinds) == [[.localCredential, .envVarReferences, .preConnectScript, .extensions]])
        #expect(spy.askedAlone.isEmpty)
        #expect(await manager.localCredentialConsent.pending(connection) == nil)
        #expect(manager.envVarReferenceConsent.pending(connection) == nil)
        #expect(LoadableExtensionGate.pendingApproval(for: connection, approvals: extensionApprovals).isEmpty)
        try await manager.preConnectScriptConsent.authorize(connection, trigger: .background)
    }

    @Test("Cancel, or a sheet nobody answers, approves nothing it listed", arguments: [ConsentAnswer.declined, .unanswered])
    func cancelApprovesNothing(answer: ConsentAnswer) async {
        spy.sheetAnswers = [answer]
        let connection = askingForEverything()

        #expect(await declined(connection) == .several)

        #expect(spy.sheets.count == 1)
        #expect(spy.askedAlone.isEmpty)
        await expectNothingApproved(connection)
    }

    @Test("Cancel withdraws a script approval an earlier connect left unspent")
    func cancelWithdrawsAnEarlierScriptApproval() async throws {
        let connection = askingForEverything()
        #expect(await declined(connection) == nil)
        spy.sheetAnswers = [.declined]
        var another = connection
        another.additionalFields[LoadableExtensionList.fieldId] = LoadableExtensionList.encode([
            Self.vec, LoadableExtension(path: "/opt/homebrew/lib/mod_spatialite.dylib")
        ])

        #expect(await declined(another) == .several)

        await #expect(throws: PreConnectScriptConsentError.needsPerson) {
            try await manager.preConnectScriptConsent.authorize(another, trigger: .background)
        }
    }

    @Test("What changes while the sheet is up is asked about again, and only what was read is approved")
    func changeUnderTheSheetAsksAgain() async {
        let connection = askingForEverything()
        // Another window of the same connection approved the variables while this sheet was open.
        spy.onSheet = { [envVars] in envVars.approve(connection) }
        spy.sheetAnswers = [.approved, .declined]

        #expect(await declined(connection) == .several)

        #expect(spy.sheets.map(\.kinds) == [
            [.localCredential, .envVarReferences, .preConnectScript, .extensions],
            [.localCredential, .preConnectScript, .extensions]
        ])
        #expect(await manager.localCredentialConsent.pending(connection) != nil)
        #expect(!LoadableExtensionGate.pendingApproval(for: connection, approvals: extensionApprovals).isEmpty)
    }

    @Test("A connection that asks for one thing asks in that thing's own words")
    func oneThingAsksAlone() async {
        var connection = DatabaseConnection(name: "Deploy", host: "db.example.com", type: .postgresql)
        connection.preConnectScript = "op signin"

        #expect(await declined(connection) == .preConnectScript)

        #expect(spy.sheets.isEmpty)
        #expect(spy.askedAlone == [.preConnectScript])
    }

    @Test("A connection that asks for nothing connects without a question")
    func nothingToAsk() async {
        #expect(await declined(DatabaseConnection(name: "Shop", host: "db.example.com", type: .postgresql)) == nil)
        #expect(spy.sheets.isEmpty)
        #expect(spy.askedAlone.isEmpty)
    }

    // MARK: - The sheet

    private func request(_ connection: DatabaseConnection) async throws -> ConnectConsentRequest {
        spy.sheetAnswers = [.declined]
        _ = await declined(connection)
        return try #require(spy.sheets.last)
    }

    @Test("The sheet shows each item's own words, both scripts and every extension file")
    func sheetListsEveryItem() async throws {
        let request = try await request(askingForEverything())
        let items = ConnectConsentPrompt.items(for: request)
        let signIn = try #require(request.localCredential).question

        #expect(items.map(\.kind) == request.kinds)
        #expect(ConnectConsentPrompt.lead(for: request).contains("4"))
        #expect(items[0].message == LocalCredentialPrompt.message(for: signIn))
        #expect(items[1].message.contains("$ORDERS_DB"))
        #expect(items[2].code.map(\.code) == ["op signin", "vpn down"])
        #expect(items[3].code.map(\.code) == [Self.vec.path])
    }

    @Test("A connection's name adds no lines to the sheet, and a hidden character in it shows")
    func nameIsShownPlainly() async throws {
        var connection = askingForEverything()
        connection.name = "Prod\n\nSafe\u{202E}"
        let request = try await request(connection)

        let title = ConnectConsentPrompt.title(for: request)

        #expect(!title.contains("\n"))
        #expect(!title.contains("\u{202E}"))
        #expect(ConnectConsentPrompt.items(for: request).allSatisfy { !$0.message.contains("\u{202E}") })
    }

    @Test("A name too long for the title says it was cut")
    func cutNameSaysSo() async throws {
        var connection = askingForEverything()
        let shown = String(repeating: "a", count: ConnectConsentPrompt.maximumNameLength)
        connection.name = shown + " - PRODUCTION"
        #expect(ConnectConsentPrompt.title(for: try await request(connection)).contains(shown + "…"))

        connection.name = shown
        #expect(!ConnectConsentPrompt.title(for: try await request(connection)).contains("…"))
    }

    private func press(_ characters: String, keyCode: UInt16, in window: NSWindow) throws {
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
        _ = window.performKeyEquivalent(with: event)
    }

    @Test("Return allows nothing, and Escape declines")
    func keysNeverAllow() async throws {
        let request = try await request(askingForEverything())
        let gate = ModalDecisionGate<ConsentAnswer>(cancellationOutcome: .success(.declined))
        var answers: [Bool] = []
        let host = NSHostingController(rootView: ConnectConsentSheet(request: request) { answers.append($0) })
        let window = AlertHelper.decisionWindow(hosting: host, title: "Consent", styleMask: [.titled, .closable], gate: gate)
        host.view.layoutSubtreeIfNeeded()

        try press("\r", keyCode: 36, in: window)
        #expect(!answers.contains(true))

        window.cancelOperation(nil)
        #expect(try await gate.value() == .declined)
    }

    @Test("A long list scrolls instead of outgrowing the screen, whatever the script's length")
    func sheetHeightIsBounded() async throws {
        var connection = askingForEverything()
        connection.preConnectScript = Array(repeating: "echo line", count: 500).joined(separator: "\n")
        let request = try await request(connection)
        let host = NSHostingController(rootView: ConnectConsentSheet(request: request) { _ in })
        host.sizingOptions = []

        let size = host.sizeThatFits(in: NSSize(width: ConnectConsentSheet.width, height: 2_000))

        #expect(size.height < 720)
    }

    private func scrollViews(in view: NSView) -> [NSScrollView] {
        view.subviews.flatMap { subview in
            [subview as? NSScrollView].compactMap { $0 } + scrollViews(in: subview)
        }
    }

    @Test("A list that scrolls keeps its scroller in sight, so an item below the fold is not allowed unnoticed")
    func foldedListKeepsItsScroller() async throws {
        var connection = askingForEverything()
        connection.preConnectScript = Array(repeating: "echo line", count: 50).joined(separator: "\n")
        let request = try await request(connection)
        let host = NSHostingController(rootView: ConnectConsentSheet(request: request) { _ in })
        host.sizingOptions = []
        let window = NSWindow(contentViewController: host)
        window.isReleasedWhenClosed = false
        window.setContentSize(host.sizeThatFits(in: NSSize(width: ConnectConsentSheet.width, height: 2_000)))
        host.view.layoutSubtreeIfNeeded()

        let list = try #require(scrollViews(in: host.view).first)

        #expect((list.documentView?.frame.height ?? 0) > list.contentSize.height)
        #expect(list.scrollerStyle == .legacy)
        #expect(list.hasVerticalScroller)
    }
}
