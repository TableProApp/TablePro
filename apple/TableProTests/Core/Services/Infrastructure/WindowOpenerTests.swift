import Foundation
@testable import TablePro
import Testing

// The presenters are WindowOpener.shared's, so one case at a time.
@MainActor
@Suite(.serialized)
struct WindowOpenerTests {
    @MainActor
    private final class Opened {
        var requests: [ConnectionFormRequest] = []
        var settings: [SettingsRequest] = []
    }

    private let opened = Opened()

    init() {
        let opened = opened
        WindowOpener.shared.setWelcomePresenter {}
        WindowOpener.shared.setConnectionFormPresenter { request, _ in
            opened.requests.append(request)
        }
        WindowOpener.shared.setIntegrationsActivityPresenter {}
        WindowOpener.shared.setSettingsPresenter { request in
            opened.settings.append(request)
        }
    }

    private func draft(of request: ConnectionFormRequest?) -> ConnectionFormDraft? {
        guard case .create(let draftId) = request else {
            Issue.record("Expected a create request")
            return nil
        }
        return ConnectionFormDraftStore.shared.consume(draftId)
    }

    @Test("New Connection asks the presenter at once for an editor with nothing chosen, which opens at the engine step")
    func newConnectionOpensTheEditorAtTheEngineStep() {
        WindowOpener.shared.openConnectionForm()

        #expect(opened.requests.count == 1)
        guard case .create = opened.requests.first else {
            Issue.record("Expected a create request")
            return
        }
        #expect(draft(of: opened.requests.first) == nil)
    }

    @Test("Each New Connection is an editor of its own")
    func eachNewConnectionIsItsOwnEditor() {
        WindowOpener.shared.openConnectionForm()
        WindowOpener.shared.openConnectionForm()

        #expect(opened.requests.count == 2)
        #expect(opened.requests.first != opened.requests.last)
    }

    @Test("Each staged draft opens its own editor")
    func eachStagedDraftOpensItsOwnEditor() {
        WindowOpener.shared.stageConnectionFormDraft(type: .mysql)
        WindowOpener.shared.openStagedConnectionForm()
        WindowOpener.shared.stageConnectionFormDraft(type: .postgresql)
        WindowOpener.shared.openStagedConnectionForm()

        #expect(opened.requests.count == 2)
        #expect(opened.requests.first != opened.requests.last)
        #expect(draft(of: opened.requests.first)?.type == .mysql)
        #expect(draft(of: opened.requests.last)?.type == .postgresql)
    }

    @Test("The staged URL reaches the editor opened for it")
    func theStagedURLReachesTheEditor() throws {
        let parsed = try ConnectionURLParser.parse("mysql://sam:secret@shop.example.com:3306/shop").get()

        WindowOpener.shared.stageConnectionFormDraft(parsedURL: parsed)
        WindowOpener.shared.openStagedConnectionForm()

        let draft = draft(of: opened.requests.first)
        #expect(draft?.parsedURL?.host == "shop.example.com")
        #expect(draft?.parsedURL?.database == "shop")
    }

    @Test("Opening with nothing staged does nothing")
    func openingWithNothingStagedDoesNothing() {
        WindowOpener.shared.openStagedConnectionForm()

        #expect(opened.requests.isEmpty)
    }

    @Test("A staged draft is opened only once")
    func aStagedDraftIsOpenedOnlyOnce() {
        WindowOpener.shared.stageConnectionFormDraft(type: .mysql)
        WindowOpener.shared.openStagedConnectionForm()
        WindowOpener.shared.openStagedConnectionForm()

        #expect(opened.requests.count == 1)
        _ = draft(of: opened.requests.first)
    }

    @Test("Staging a second draft discards the first")
    func stagingASecondDraftDiscardsTheFirst() {
        WindowOpener.shared.stageConnectionFormDraft(type: .mysql)
        WindowOpener.shared.stageConnectionFormDraft(type: .postgresql)
        WindowOpener.shared.openStagedConnectionForm()

        #expect(opened.requests.count == 1)
        #expect(draft(of: opened.requests.first)?.type == .postgresql)
    }

    @Test("Editing a connection asks for that connection's editor")
    func editingAConnectionAsksForItsEditor() {
        let connectionId = UUID()

        WindowOpener.shared.openConnectionForm(editing: connectionId)

        #expect(opened.requests == [.edit(connectionId: connectionId)])
    }

    @Test("Editing the same connection twice asks for the same editor")
    func editingTheSameConnectionTwiceAsksForTheSameEditor() {
        let connectionId = UUID()

        WindowOpener.shared.openConnectionForm(editing: connectionId)
        WindowOpener.shared.openConnectionForm(editing: connectionId)

        #expect(opened.requests.count == 2)
        #expect(opened.requests.first == opened.requests.last)
    }

    @Test("A call made before its presenter is registered runs once it arrives")
    func aQueuedCallRunsOnceItsPresenterArrives() {
        let opener = WindowOpener()
        var requests: [ConnectionFormRequest] = []
        let connectionId = UUID()

        opener.openConnectionForm(editing: connectionId)
        #expect(requests.isEmpty, "No presenter yet, so the call has to wait")

        opener.setConnectionFormPresenter { request, _ in requests.append(request) }

        #expect(requests == [.edit(connectionId: connectionId)])
    }

    // Lets the windows migrate to AppKit one at a time.
    @Test("Registering one presenter does not discard another's queued call")
    func registeringOnePresenterKeepsAnothersQueuedCall() {
        let opener = WindowOpener()
        var requests: [ConnectionFormRequest] = []
        let connectionId = UUID()

        opener.openConnectionForm(editing: connectionId)
        opener.setWelcomePresenter {}
        #expect(requests.isEmpty, "The connection editor still has no presenter")

        opener.setConnectionFormPresenter { request, _ in requests.append(request) }

        #expect(requests == [.edit(connectionId: connectionId)])
    }

    @Test("The requested Settings pane reaches the presenter")
    func theRequestedSettingsPaneReachesThePresenter() {
        WindowOpener.shared.openSettings(tab: .plugins)

        #expect(opened.settings == [.open(.root(.plugins))])
    }

    @Test("Opening Settings without a pane asks for none")
    func openingSettingsWithoutAPaneAsksForNone() {
        WindowOpener.shared.openSettings()

        #expect(opened.settings == [.open(nil)])
    }

    // The pane used to travel through UserDefaults, so a queued call opened on whatever was stored.
    @Test("A Settings call queued before its presenter keeps its pane")
    func aQueuedSettingsCallKeepsItsPane() {
        let opener = WindowOpener()
        var settings: [SettingsRequest] = []

        opener.openSettings(tab: .ai)
        #expect(settings.isEmpty, "No presenter yet, so the call has to wait")

        opener.setSettingsPresenter { settings.append($0) }

        #expect(settings == [.open(.root(.ai))])
    }

    @Test("A Settings link routes its pane to the presenter")
    func aSettingsLinkRoutesItsPane() async {
        await LaunchIntentRouter.shared.route(.openSettings(.root(.mcp)))

        #expect(opened.settings == [.open(.root(.mcp))])
    }

    @Test("A bare Settings link asks for no pane")
    func aBareSettingsLinkAsksForNoPane() async {
        await LaunchIntentRouter.shared.route(.openSettings(nil))

        #expect(opened.settings == [.open(nil)])
    }
}
