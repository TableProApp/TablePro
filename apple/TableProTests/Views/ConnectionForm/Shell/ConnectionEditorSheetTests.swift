//
//  ConnectionEditorSheetTests.swift
//  TableProTests
//

import AppKit
import Combine
import Foundation
import SwiftUI
import TableProPluginKit
import TableProTestSupport
import Testing

@testable import TablePro

// An editor made from a store, so its form is up from the start.
@MainActor
private struct Editor {
    let controller: ConnectionEditorSheetController
    let content: ConnectionEditorViewController

    var store: ConnectionEditorStore { content.store }
    var tabBar: ConnectionEditorPaneTabBar { content.tabBar }
    var detail: ConnectionEditorDetailViewController { content.detail }
    var window: NSWindow? { controller.window }
    var closeVerdict: ConnectionEditorCloseGuard.Verdict { controller.closeVerdict }

    func open(on facet: ConnectionEditorFacetChoice?) { controller.open(on: facet) }
    func requestClose() { controller.requestClose() }
    func resolveClose(_ choice: ConnectionEditorCloseGuard.Choice) { controller.resolveClose(choice) }
    func close() { controller.close() }
}

// A recorder the question's own task can write to.
@MainActor
private final class DiscardQuestion {
    var wasAsked = false
}

@MainActor
struct ConnectionEditorSheetTests {
    private func postgres(name: String = "Orders") -> DatabaseConnection {
        DatabaseConnection(
            name: name,
            host: "db.example.com",
            port: 5_432,
            database: "orders",
            username: "app",
            type: .postgresql
        )
    }

    private func makeController(
        _ fixture: ConnectionEditorStoreFixture,
        _ request: ConnectionEditorStore.Request,
        facet: ConnectionEditorFacetChoice? = nil
    ) throws -> Editor {
        let controller = ConnectionEditorSheetController(store: fixture.makeStore(request), facet: facet)
        return Editor(controller: controller, content: try #require(controller.form))
    }

    private func newConnection(_ fixture: ConnectionEditorStoreFixture) -> ConnectionEditorSheetController {
        ConnectionEditorSheetController(newConnectionMaking: { fixture.makeStore($0) })
    }

    private func segment(of pane: ConnectionEditorPane, in controller: Editor) -> Int? {
        controller.tabBar.index(of: pane)
    }

    private func tab(_ pane: ConnectionEditorPane, in controller: Editor) -> ConnectionEditorPaneTab? {
        controller.tabBar.tabs.first { $0.pane == pane }
    }

    // A SOCKS proxy with no host is an issue on SSH & Proxies, in the Network pane.
    private func raiseProxyIssue(_ store: ConnectionEditorStore) throws -> FieldIssue {
        try #require(store.availableTransports.contains(.socksProxy))
        store.selectTransport(.socksProxy)
        return try #require(store.issues(for: .sshAndProxies).first { $0.blocksSave })
    }

    // MARK: - Pane tabs

    @Test("The tabs are the four panes, in order, each holding its facets")
    func tabsListThePanes() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let postgres = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        let sqlite = try makeController(fixture, .new(type: .sqlite, parsedURL: nil))
        defer {
            postgres.close()
            sqlite.close()
        }

        for controller in [postgres, sqlite] {
            let panes = controller.tabBar.tabs.map(\.pane)
            #expect(panes == ConnectionEditorPane.allCases)
            #expect(controller.tabBar.control.segmentCount == 4)
            #expect((0..<4).map { controller.tabBar.control.label(forSegment: $0) } == panes.map(\.title))
        }
        #expect(postgres.store.layout.facets(in: .network).map(\.facet) == [.sshAndProxies, .sslTLS])
        #expect(postgres.store.layout.facets(in: .general).map(\.facet) == [.general, .appearance])
        #expect(postgres.store.layout.facets(in: .safety).map(\.facet) == [.safeMode, .aiAndMCP])
        #expect(postgres.store.layout.facets(in: .advanced).map(\.facet) == [.startup, .advanced])
        #expect(!sqlite.store.layout.facets(in: .network).contains { $0.facet == .sslTLS })
    }

    @Test("Every facet belongs to exactly one pane")
    func everyFacetHasOnePane() {
        let placed = ConnectionEditorPane.allCases.flatMap(\.facets)
        #expect(placed.count == ConnectionFacet.allCases.count)
        #expect(Set(placed) == Set(ConnectionFacet.allCases))
    }

    @Test("The tabs follow the store's selection, and a click on a tab writes it back")
    func tabSelectionIsTwoWay() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        defer { controller.close() }
        let safety = try #require(segment(of: .safety, in: controller))

        #expect(controller.tabBar.control.selectedSegment == segment(of: .general, in: controller))
        #expect(controller.detail.shownContent == .pane(.general))

        controller.store.selectedFacet = .appearance
        try await waitUntil { controller.detail.shownContent == .pane(.general) }
        #expect(controller.tabBar.control.selectedSegment == segment(of: .general, in: controller))

        controller.store.selectedFacet = .sslTLS
        try await waitUntil { controller.detail.shownContent == .pane(.network) }
        #expect(controller.tabBar.control.selectedSegment == segment(of: .network, in: controller))

        controller.tabBar.control.selectedSegment = safety
        _ = controller.tabBar.control.sendAction(controller.tabBar.control.action, to: controller.tabBar.control.target)
        #expect(controller.store.selectedPane == .safety)
        #expect(controller.store.selectedFacet == .safeMode)
        #expect(controller.detail.shownContent == .pane(.safety))
        #expect(controller.detail.visitedPanes == [.general, .network, .safety])
    }

    @Test("The tabs stay in the bar above the panes while the panes switch under them")
    func tabsStayAboveThePanes() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        defer { controller.close() }
        let control = controller.tabBar.control
        let general = try #require(controller.detail.host(for: .general))
        try await waitUntil { general.view.window != nil }
        let strip = try #require(control.superview)
        #expect(control.window === controller.window)
        #expect(!control.isDescendant(of: controller.detail.view))
        // A nested split item's accessory gets AppKit's hard edge, a lighter band than the sheet in dark mode.
        let ancestors = sequence(first: control as NSView) { $0.superview }
        #expect(!ancestors.contains { $0 is NSSplitView })
        let stripFrame = strip.convert(strip.bounds, to: nil)
        let paneFrame = controller.detail.view.convert(controller.detail.view.bounds, to: nil)
        let pixel = 1 / (controller.window?.backingScaleFactor ?? 1)
        #expect(stripFrame.minY >= paneFrame.maxY - pixel)

        control.selectedSegment = try #require(segment(of: .network, in: controller))
        _ = control.sendAction(control.action, to: control.target)

        try await waitUntil { controller.detail.shownContent == .pane(.network) }
        #expect(control.superview === strip)
        #expect(control.window === controller.window)
        #expect(controller.detail.host(for: .network)?.view.window === controller.window)
        #expect(general.view.window == nil)
    }

    @Test(
        "Keyboard focus on the tabs stays on them when they switch the pane",
        .enabled("Full Keyboard Access lets a segmented control take focus") {
            await MainActor.run { NSApplication.shared.isFullKeyboardAccessEnabled }
        }
    )
    func tabFocusSurvivesAPaneSwitch() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        defer { controller.close() }
        let control = controller.tabBar.control
        let window = try #require(controller.window)
        try await waitUntil { control.window === window }
        try #require(window.makeFirstResponder(control))

        control.selectedSegment = try #require(segment(of: .safety, in: controller))
        _ = control.sendAction(control.action, to: control.target)

        try await waitUntil { controller.detail.shownContent == .pane(.safety) }
        #expect(window.firstResponder === control)
    }

    @Test("focus(on:) opens the issue's pane without giving the tabs the keyboard")
    func focusSelectsTheIssuePane() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let controller = try makeController(fixture, .edit(connectionId: connection.id))
        defer { controller.close() }
        let issue = try raiseProxyIssue(controller.store)
        let network = try #require(segment(of: .network, in: controller))

        controller.store.focus(on: issue)

        try await waitUntil { controller.tabBar.control.selectedSegment == network }
        #expect(controller.detail.shownContent == .pane(.network))
        #expect(controller.window?.firstResponder !== controller.tabBar.control)
    }

    @Test("The issue mark shows on a pane's tab while it has an error and goes when it is fixed")
    func issueMarkAppearsAndClears() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let controller = try makeController(fixture, .edit(connectionId: connection.id))
        defer { controller.close() }
        #expect(!controller.tabBar.tabs.contains { $0.hasIssues })

        let issue = try raiseProxyIssue(controller.store)
        try await waitUntil { tab(.network, in: controller)?.hasIssues == true }
        let network = try #require(segment(of: .network, in: controller))
        #expect(controller.tabBar.control.image(forSegment: network) != nil)
        #expect(controller.tabBar.control.toolTip(forSegment: network)?.contains(issue.message) == true)
        #expect(tab(.general, in: controller)?.hasIssues == false)

        controller.store.update { $0.socksProxy.host = "proxy.example.com" }
        try await waitUntil { tab(.network, in: controller)?.hasIssues == false }
        #expect(controller.tabBar.control.image(forSegment: network) == nil)
        #expect(controller.tabBar.control.toolTip(forSegment: network) == nil)
    }

    @Test("The issue mark is red on a plain tab and takes the text color on the selected one")
    func issueMarkFollowsSelection() throws {
        let plain = try #require(ConnectionEditorPaneTabBar.issueMark(selected: false))
        let selected = try #require(ConnectionEditorPaneTabBar.issueMark(selected: true))
        #expect(!plain.isTemplate)
        #expect(selected.isTemplate)
    }

    // MARK: - Opening on a facet

    @Test("A caller's facet opens its pane scrolled to it; one the type lacks leaves it on General")
    func opensOnTheNamedFacet() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let appearance = try makeController(fixture, .new(type: .postgresql, parsedURL: nil), facet: .named(.appearance))
        let sqlite = try makeController(fixture, .new(type: .sqlite, parsedURL: nil), facet: .named(.sslTLS))
        defer {
            appearance.close()
            sqlite.close()
        }

        #expect(appearance.store.selectedFacet == .appearance)
        #expect(appearance.detail.shownContent == .pane(.general))
        #expect(appearance.store.focusRequest?.facet == .appearance)
        #expect(appearance.store.focusRequest?.movesFocus == false)
        #expect(sqlite.store.selectedFacet == .general)
    }

    @Test("A recovery opens the pane of the first issue that blocks Save, at the field")
    func recoveryOpensOnTheFirstIssue() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let controller = try makeController(fixture, .edit(connectionId: connection.id))
        defer { controller.close() }
        let issue = try raiseProxyIssue(controller.store)
        controller.store.selectedFacet = .general

        controller.open(on: .firstIssue)

        #expect(controller.store.selectedFacet == .sshAndProxies)
        #expect(controller.store.focusRequest?.row == issue.row)
        #expect(controller.store.focusRequest?.movesFocus == true)
        #expect(controller.tabBar.control.selectedSegment == segment(of: .network, in: controller))
    }

    @Test("The opener hands the facet to the presenter, and a new connection asks for none")
    func openerCarriesTheFacet() {
        let opener = WindowOpener()
        var opened: [(ConnectionFormRequest, ConnectionEditorFacetChoice?)] = []
        opener.setConnectionFormPresenter { opened.append(($0, $1)) }
        let id = UUID()

        opener.openConnectionForm(editing: id, facet: .firstIssue)
        opener.stageConnectionFormDraft(type: .postgresql)
        opener.openStagedConnectionForm()

        #expect(opened.count == 2)
        #expect(opened.first?.0 == .edit(connectionId: id))
        #expect(opened.first?.1 == .firstIssue)
        #expect(opened.last?.1 == nil)
        if case .create(let draftId) = opened.last?.0 {
            _ = ConnectionFormDraftStore.shared.consume(draftId)
        }
    }

    @Test("A new connection with nothing chosen opens at the engine step; a staged engine or URL opens the form")
    func openerStartsANewConnectionAtTheStep() {
        let opener = WindowOpener()
        var opened: [ConnectionFormRequest] = []
        opener.setConnectionFormPresenter { request, _ in opened.append(request) }

        opener.openConnectionForm()
        opener.openConnectionForm()

        #expect(opened.count == 2)
        #expect(Set(opened).count == 2)
        for request in opened {
            guard case .create(let draftId) = request else {
                Issue.record("Expected a new connection")
                continue
            }
            #expect(ConnectionFormDraftStore.shared.consume(draftId) == nil)
        }
    }

    // MARK: - Steps

    @Test("A new connection starts at the engine step, and Continue makes the form for the engine")
    func newConnectionStartsAtTheEngineStep() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = newConnection(fixture)
        defer { controller.close() }

        #expect(controller.step == .engine)
        #expect(controller.store == nil)
        #expect(controller.form == nil)
        #expect(controller.window?.title == String(localized: "New Connection"))
        #expect(controller.closeVerdict == .close)

        controller.engineChosen(.postgresql)

        let store = try #require(controller.store)
        #expect(controller.step == .form)
        #expect(store.isNew)
        #expect(store.draft.type == .postgresql)
        #expect(store.window === controller.window)
        #expect(controller.form?.footer?.rootView.actions.back != nil)
    }

    @Test("Back returns to the step with the engine chosen, and another engine retypes the same draft")
    func backRetypesTheDraft() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = newConnection(fixture)
        defer { controller.close() }
        controller.engineChosen(.postgresql)
        let store = try #require(controller.store)
        store.update { $0.name = "Orders" }

        controller.goBack()

        #expect(controller.step == .engine)
        #expect(store.isChoosingType)
        #expect(controller.store === store)

        controller.engineChosen(.mysql)

        #expect(controller.step == .form)
        #expect(!store.isChoosingType)
        #expect(store.draft.type == .mysql || store.pendingRetype != nil)
        #expect(store.draft.name == "Orders")
    }

    @Test("Use URL on the first step opens the form filled from the URL")
    func useURLFillsTheForm() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = newConnection(fixture)
        defer { controller.close() }
        let parsed = try ConnectionURLParser.parse("postgresql://app@db.example.com:5433/orders").get()

        controller.useURL(parsed)

        let store = try #require(controller.store)
        #expect(controller.step == .form)
        #expect(store.draft.type == .postgresql)
        #expect(store.draft.host == "db.example.com")
        #expect(store.draft.database == "orders")
    }

    @Test("Import from URL is a page of the sheet: Back leads to the engine step, Continue to the filled form")
    func importFromURLIsAPage() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = newConnection(fixture)
        defer { controller.close() }

        let engineStep = controller.container.shown
        controller.showURLStep()
        let urlStep = controller.container.shown

        #expect(controller.step == .url)
        #expect(controller.window?.attachedSheet == nil)
        #expect(controller.window?.title == String(localized: "Import from URL"))

        // The same pages come back, holding what was typed and picked on them.
        controller.backFromURLStep()
        #expect(controller.step == .engine)
        #expect(controller.container.shown === engineStep)

        controller.showURLStep()
        #expect(controller.container.shown === urlStep)
        controller.useURL(try ConnectionURLParser.parse("mysql://app@db.example.com/shop").get())

        let store = try #require(controller.store)
        #expect(controller.step == .form)
        #expect(store.draft.type == .mysql)
        #expect(store.draft.database == "shop")
    }

    @Test("A request for the URL page opens a new connection there, and Cancel ends it")
    func urlPageRequestStartsThere() throws {
        let opener = WindowOpener()
        var opened: [ConnectionFormRequest] = []
        opener.setConnectionFormPresenter { request, _ in opened.append(request) }

        opener.openConnectionFormForURL()

        guard case .create(let draftId) = try #require(opened.first) else {
            Issue.record("Expected a new connection")
            return
        }
        let draft = try #require(ConnectionFormDraftStore.shared.consume(draftId))
        #expect(draft.opensURLPage)
        #expect(draft.type == nil)
        #expect(draft.parsedURL == nil)

        let fixture = try ConnectionEditorStoreFixture()
        let controller = ConnectionEditorSheetController(startingAt: .url, newConnectionMaking: { fixture.makeStore($0) })

        #expect(controller.step == .url)
        #expect(controller.store == nil)

        controller.cancelEngineStep()

        #expect(controller.hasEnded)
    }

    @Test("Cancel on the first step ends the editor")
    func cancelOnTheFirstStepEnds() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = newConnection(fixture)

        controller.cancelEngineStep()

        #expect(controller.hasEnded)
    }

    @Test("Cancel on the step after Back ends an untouched new connection")
    func cancelAfterBackEnds() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = newConnection(fixture)
        controller.engineChosen(.postgresql)
        controller.goBack()

        controller.cancelEngineStep()

        #expect(controller.hasEnded)
        #expect(controller.store?.isClosing == true)
    }

    @Test("Change… on a saved connection shows the step under its own title; Cancel returns to the form")
    func changeTypeReturnsToTheForm() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let editor = try makeController(fixture, .edit(connectionId: connection.id))
        defer { editor.close() }
        let controller = editor.controller
        #expect(editor.content.footer?.rootView.actions.back == nil)

        editor.store.isChoosingType = true

        try await waitUntil { controller.step == .engine }
        #expect(controller.window?.title == String(localized: "Change Database Type"))

        controller.cancelEngineStep()

        #expect(controller.step == .form)
        #expect(!editor.store.isChoosingType)
        #expect(!controller.hasEnded)
        #expect(editor.store.draft.type == .postgresql)
        #expect(controller.window?.title == "Orders")
    }

    // A saved connection with an edited host, on an SSH profile.
    private func editorOnBastion(_ fixture: ConnectionEditorStoreFixture) throws -> Editor {
        let bastion = SSHProfile(name: "Bastion", host: "bastion.example.com", username: "ops")
        #expect(fixture.sshProfiles.addProfile(bastion))
        let connection = postgres()
        fixture.seed([connection])
        let editor = try makeController(fixture, .edit(connectionId: connection.id))
        editor.store.selectTransport(.ssh)
        editor.store.selectSSHProfile(bastion.id)
        editor.store.update { $0.host = "replica.example.com" }
        return editor
    }

    @Test("A profile is a page of the sheet, and Back returns to the form with the draft as it was")
    func profileIsAPage() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let editor = try editorOnBastion(fixture)
        defer { editor.close() }
        let controller = editor.controller
        let draft = editor.store.draft

        editor.store.presentSSHProfileEditing()

        try await waitUntil { controller.step == .profile }
        #expect(controller.container.shown !== editor.content)
        #expect(controller.window?.attachedSheet == nil)
        #expect(controller.window?.title == String(localized: "Edit SSH Profile"))

        controller.goBackFromProfile()

        #expect(controller.step == .form)
        #expect(controller.container.shown === editor.content)
        #expect(controller.window?.title == "Orders")
        #expect(editor.store.profilePage == nil)
        #expect(editor.store.draft == draft)
        #expect(!controller.hasEnded)
    }

    @Test("Saving a profile returns to the form")
    func savedProfileReturnsToTheForm() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let editor = try editorOnBastion(fixture)
        defer { editor.close() }
        editor.store.presentCredentialProfileCreation()
        try await waitUntil { editor.controller.step == .profile }
        let profile = CredentialProfile(name: "Reader", username: "reader", passwordMode: .prompt)
        #expect(fixture.credentialProfiles.addProfile(profile))

        editor.store.didSaveCredentialProfile(profile)

        try await waitUntil { editor.controller.step == .form }
        #expect(editor.controller.container.shown === editor.content)
        #expect(editor.store.draft.credentials.mode == .profile(id: profile.id))
        #expect(editor.store.draft.host == "replica.example.com")
    }

    @Test("Cmd+W on a changed profile asks before it drops the changes, and never ends the editor")
    func changedProfileAsksBeforeBack() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let editor = try editorOnBastion(fixture)
        defer { editor.close() }
        let controller = editor.controller
        editor.store.presentSSHProfileCreation()
        try await waitUntil { controller.step == .profile }
        controller.updateProfileChanges(true)
        let question = DiscardQuestion()

        controller.goBackFromProfile { _ in
            question.wasAsked = true
            return false
        }
        try await waitUntil { question.wasAsked }
        #expect(controller.step == .profile)
        #expect(controller.hasProfileChanges)

        controller.goBackFromProfile { _ in true }
        try await waitUntil { controller.step == .form }
        #expect(!controller.hasProfileChanges)

        editor.store.presentSSHProfileCreation()
        try await waitUntil { controller.step == .profile }
        controller.requestClose()
        #expect(controller.step == .form)
        #expect(!controller.hasEnded)
    }

    @Test("Duplicate ends this editor first, so the copy's editor can take the sheet")
    func duplicateHandsTheSheetToTheCopy() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let editor = try makeController(fixture, .edit(connectionId: connection.id))
        defer { editor.close() }

        let duplicate = try #require(editor.store.duplicateSavedConnection())

        #expect(editor.controller.followUp == .edit(connectionId: duplicate.id))
        #expect(editor.controller.hasEnded)
        #expect(fixture.storage.loadConnection(id: duplicate.id) != nil)
    }

    @Test("Only Welcome and connection windows hold an editor sheet")
    func hostWindows() {
        #expect(ConnectionEditorHost.canHost(identifier: WindowIdentifier.welcome))
        #expect(ConnectionEditorHost.canHost(identifier: WindowIdentifier.connection))
        #expect(!ConnectionEditorHost.canHost(identifier: WindowIdentifier.dataFile))
        #expect(!ConnectionEditorHost.canHost(identifier: WindowIdentifier.settings))
        #expect(!ConnectionEditorHost.canHost(identifier: WindowIdentifier.setupGuide))
        #expect(!ConnectionEditorHost.canHost(identifier: WindowIdentifier.connectionForm))
        #expect(!ConnectionEditorHost.canHost(identifier: nil))
    }

    // MARK: - Title

    @Test("The sheet is never blank-titled: the saved name stands in while Name is empty")
    func titleIsNeverBlank() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(name: "Orders")
        fixture.seed([connection])
        let fresh = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        let edited = try makeController(fixture, .edit(connectionId: connection.id))
        defer {
            fresh.close()
            edited.close()
        }

        #expect(fresh.window?.title == String(localized: "New Connection"))
        #expect(edited.window?.title == "Orders")

        edited.store.update { $0.name = "" }
        try await waitUntil { edited.store.draft.name.isEmpty }
        #expect(edited.window?.title == "Orders")

        edited.store.update { $0.name = "Billing" }
        try await waitUntil { edited.window?.title == "Billing" }
    }

    // MARK: - Record missing

    @Test("A connection deleted elsewhere shows the empty state with no panes to pick")
    func recordMissingShowsEmptyState() throws {
        let fixture = try ConnectionEditorStoreFixture()
        fixture.seed([postgres()])
        let controller = try makeController(fixture, .edit(connectionId: UUID()))
        defer { controller.close() }

        #expect(controller.tabBar.tabs.isEmpty)
        #expect(controller.tabBar.control.isHiddenOrHasHiddenAncestor)
        #expect(controller.content.header?.isHidden == true)
        #expect(controller.detail.shownContent == .recordMissing)
        #expect(controller.closeVerdict == .close)
    }

    @Test("A connection deleted while the editor is open collapses the tab bar")
    func deletionWhileOpenCollapsesTheTabs() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let controller = try makeController(fixture, .edit(connectionId: connection.id))
        defer { controller.close() }
        let control = controller.tabBar.control
        try await waitUntil { control.window === controller.window }

        fixture.storage.deleteConnection(connection)
        fixture.events.connectionUpdated.send(nil)

        try await waitUntil { controller.detail.shownContent == .recordMissing }
        #expect(control.isHiddenOrHasHiddenAncestor)
        #expect(control.superview?.isHidden == true)
    }

    // MARK: - Size

    @Test("The sheet's ideal size is 640 by 700, its height kept 80 points inside the screen and never under 480")
    func idealSize() {
        #expect(ConnectionEditorSheetSize.idealContentSize(visibleHeight: 1_000) == NSSize(width: 640, height: 700))
        #expect(ConnectionEditorSheetSize.idealContentSize(visibleHeight: 640) == NSSize(width: 640, height: 560))
        #expect(ConnectionEditorSheetSize.idealContentSize(visibleHeight: 500) == NSSize(width: 640, height: 480))
    }

    @Test("A sheet stays inside the window it hangs on, lowering its minimum for a short window")
    func sheetFitsItsWindow() {
        #expect(ConnectionEditorSheetSize.idealContentSize(visibleHeight: 1_000, hostContentHeight: 548) == NSSize(width: 640, height: 548))
        #expect(ConnectionEditorSheetSize.idealContentSize(visibleHeight: 1_000, hostContentHeight: 900) == NSSize(width: 640, height: 700))
        #expect(ConnectionEditorSheetSize.idealContentSize(visibleHeight: 1_000, hostContentHeight: 408) == NSSize(width: 640, height: 408))
        #expect(ConnectionEditorSheetSize.minimumContentSize(hostContentHeight: 408) == NSSize(width: 560, height: 408))
        #expect(ConnectionEditorSheetSize.minimumContentSize(hostContentHeight: 900) == ConnectionEditorSheetSize.minimum)
    }

    @Test("The sheet resizes above the editor's minimum, has no toolbar and is never restored")
    func sheetSizeLimits() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        defer { controller.close() }
        let window = try #require(controller.window)
        let content = window.contentRect(forFrameRect: window.frame).size

        #expect(window.contentMinSize == ConnectionEditorSheetSize.minimum)
        #expect(abs(content.width - 640) < 1)
        #expect(content.height >= 480)
        #expect(window.styleMask.contains(.resizable))
        #expect(window.toolbar == nil)
        #expect(!window.isRestorable)
        #expect(window.identifier?.rawValue == WindowIdentifier.connectionForm)
    }

    // MARK: - Close guard

    @Test("Closing asks to save only when there is something Save could write")
    func closeVerdict() {
        #expect(ConnectionEditorCloseGuard.verdict(hasUnsavedChanges: false, isRecordMissing: false, connectionName: "Orders") == .close)
        #expect(ConnectionEditorCloseGuard.verdict(hasUnsavedChanges: true, isRecordMissing: true, connectionName: "Orders") == .close)
        let verdict = ConnectionEditorCloseGuard.verdict(hasUnsavedChanges: true, isRecordMissing: false, connectionName: "Orders")
        #expect(verdict == .askToSave(ConnectionEditorSavePrompt(connectionName: "Orders")))
        #expect(ConnectionEditorSavePrompt(connectionName: "Orders").title
            == String(format: String(localized: "Do you want to save the changes to “%@”?"), "Orders"))
    }

    @Test("The alert's buttons map to Save, Cancel and Don't Save in that order")
    func closeChoices() {
        let alert = ConnectionEditorCloseGuard.makeAlert(ConnectionEditorSavePrompt(connectionName: "Orders"))
        let titles = alert.buttons.map { $0.title }
        #expect(titles == [
            String(localized: "Save"), String(localized: "Cancel"), String(localized: "Don't Save"),
        ])
        #expect(ConnectionEditorCloseGuard.choice(for: .alertFirstButtonReturn) == .save)
        #expect(ConnectionEditorCloseGuard.choice(for: .alertSecondButtonReturn) == .cancel)
        #expect(ConnectionEditorCloseGuard.choice(for: .alertThirdButtonReturn) == .dontSave)
    }

    @Test("With Save blocked the alert says why and offers only Cancel and Don't Save, neither on Return")
    func blockedSaveAlert() {
        let reason = "Enter a port from 1 to 65535."
        let prompt = ConnectionEditorSavePrompt(connectionName: "Orders", blockingIssue: reason)
        let alert = ConnectionEditorCloseGuard.makeAlert(prompt)
        let titles = alert.buttons.map { $0.title }

        #expect(!prompt.canSave)
        #expect(titles == [String(localized: "Cancel"), String(localized: "Don't Save")])
        #expect(alert.buttons.first?.keyEquivalent == "\u{1B}")
        #expect(!alert.buttons.contains { $0.keyEquivalent == "\r" })
        #expect(alert.messageText == String(format: String(localized: "The changes to “%@” can't be saved yet."), "Orders"))
        #expect(alert.informativeText.hasPrefix(reason))
        #expect(ConnectionEditorCloseGuard.choice(for: .alertFirstButtonReturn, canSave: false) == .cancel)
        #expect(ConnectionEditorCloseGuard.choice(for: .alertSecondButtonReturn, canSave: false) == .dontSave)
    }

    @Test("A blocked close names the issue, and Cancel keeps the window and goes to it")
    func blockedCancelRevealsTheIssue() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let blocked = try makeController(fixture, .edit(connectionId: connection.id))
        defer { blocked.close() }
        blocked.store.update { $0.host = "replica.example.com" }
        blocked.store.setPort("99999")
        blocked.store.selectedFacet = .appearance

        guard case .askToSave(let prompt) = blocked.closeVerdict else {
            Issue.record("Expected the close to ask")
            return
        }
        #expect(prompt.blockingIssue == blocked.store.firstBlockingIssue?.message)
        blocked.resolveClose(.cancel)

        #expect(!blocked.store.isClosing)
        #expect(blocked.store.selectedFacet == .general)
        #expect(fixture.storage.loadConnection(id: connection.id)?.host == "db.example.com")
    }

    @Test("Cancel on an untouched editor closes it at once")
    func cancelWithoutEditsCloses() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let controller = try makeController(fixture, .edit(connectionId: connection.id))

        #expect(controller.closeVerdict == .close)
        controller.requestClose()

        #expect(controller.store.isClosing)
    }

    @Test("Don't Save closes without writing; a Save that fails keeps the window; one that lands closes it")
    func closeChoicesAct() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])

        let discarding = try makeController(fixture, .edit(connectionId: connection.id))
        discarding.store.update { $0.host = "replica.example.com" }
        #expect(discarding.closeVerdict == .askToSave(ConnectionEditorSavePrompt(connectionName: "Orders")))
        discarding.resolveClose(.dontSave)
        #expect(discarding.store.isClosing)
        #expect(fixture.storage.loadConnection(id: connection.id)?.host == "db.example.com")

        let blocked = try makeController(fixture, .edit(connectionId: connection.id))
        defer { blocked.close() }
        blocked.store.setPort("99999")
        blocked.store.selectedFacet = .appearance
        blocked.resolveClose(.save)
        #expect(!blocked.store.isClosing)
        #expect(blocked.store.selectedFacet == .general)

        let saving = try makeController(fixture, .edit(connectionId: connection.id))
        saving.store.update { $0.host = "replica.example.com" }
        saving.resolveClose(.save)
        #expect(saving.store.isClosing)
        #expect(fixture.storage.loadConnection(id: connection.id)?.host == "replica.example.com")
    }

    @Test("Save in the close question stores a new connection without connecting, which Connect does")
    func closeSaveDoesNotConnect() throws {
        let fixture = try ConnectionEditorStoreFixture()
        var connected: [UUID] = []

        let closing = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        closing.store.connectAction = { connected.append($0.id) }
        closing.store.update { $0.name = "Orders" }
        guard case .askToSave = closing.closeVerdict else {
            Issue.record("Expected the close to ask")
            return
        }
        closing.resolveClose(.save)
        #expect(closing.store.isClosing)
        #expect(fixture.storage.loadConnection(id: closing.store.connectionId) != nil)
        #expect(connected.isEmpty)

        let committing = try makeController(fixture, .new(type: .postgresql, parsedURL: nil))
        committing.store.connectAction = { connected.append($0.id) }
        committing.store.update { $0.name = "Invoices" }
        committing.content.commit()
        #expect(connected == [committing.store.connectionId])
    }

    // MARK: - Header and footer

    @Test("The header names the engine and where the saved connection goes, and the engine alone before a file")
    func headerSubtitle() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let edited = fixture.makeStore(.edit(connectionId: connection.id))
        let fresh = fixture.makeStore(.new(type: .postgresql, parsedURL: nil))
        let file = fixture.makeStore(.new(type: .sqlite, parsedURL: nil))
        let onHost = { (store: ConnectionEditorStore, host: String) in
            String(format: String(localized: "%1$@ on %2$@"), store.traits.displayName, host)
        }

        #expect(edited.headerSubtitle == onHost(edited, "db.example.com"))
        fresh.update {
            $0.host = ""
            $0.database = ""
        }
        #expect(fresh.headerSubtitle == onHost(fresh, ConnectionEditorEngine.resolvedHost(fresh.draft, fresh.traits)))
        #expect(file.headerSubtitle == file.traits.displayName)
    }

    @Test("A test result too long for one line beside Test and Back wraps, and the footer grows to hold it")
    func longTestResultWrapsInTheFooter() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let controller = newConnection(fixture)
        defer { controller.close() }
        controller.engineChosen(.postgresql)
        let form = try #require(controller.form)
        let store = try #require(controller.store)
        let footer = try #require(form.footer)
        #expect(footer.rootView.actions.back != nil)
        form.view.layoutSubtreeIfNeeded()
        let resting = footer.view.frame.height
        let width = form.view.bounds.width
        #expect(width >= ConnectionEditorSheetSize.minimum.width)

        store.testState = .succeeded(ConnectionTestSuccess(serverName: "PostgreSQL 17.6", elapsedMilliseconds: 12, warning: nil))
        try await waitUntil {
            form.view.layoutSubtreeIfNeeded()
            return footer.view.frame.height > resting
        }
        let wrapped = footer.view.frame.height
        #expect(wrapped == footer.sizeThatFits(in: NSSize(width: width, height: .greatestFiniteMagnitude)).height.rounded(.up))

        store.testState = .idle
        try await waitUntil {
            form.view.layoutSubtreeIfNeeded()
            return footer.view.frame.height == resting
        }
    }

    @Test("Connect and Save stay on while a field blocks them; pressing one goes to the field")
    func primaryJumpsToTheIssue() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let controller = try makeController(fixture, .edit(connectionId: connection.id))
        defer { controller.close() }
        let issue = try raiseProxyIssue(controller.store)
        controller.store.selectedFacet = .general

        #expect(!controller.store.canSave)
        #expect(controller.store.canCommit)
        controller.content.commit()

        #expect(!controller.store.isClosing)
        #expect(controller.store.selectedPane == .network)
        #expect(controller.store.focusRequest?.row == issue.row)
        #expect(controller.store.isRevealed(issue))
    }

    @Test("The editor reports how it ended: saved, connected, deleted or cancelled")
    func finishReportsTheOutcome() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        var outcomes: [ConnectionEditorOutcome] = []

        let saving = fixture.makeStore(.edit(connectionId: connection.id))
        saving.finishAction = { outcomes.append($0) }
        saving.update { $0.host = "replica.example.com" }
        saving.commit()

        let connecting = fixture.makeStore(.new(type: .postgresql, parsedURL: nil))
        connecting.connectAction = { _ in }
        connecting.finishAction = { outcomes.append($0) }
        connecting.update { $0.name = "Invoices" }
        connecting.commit()

        let cancelling = fixture.makeStore(.edit(connectionId: connection.id))
        cancelling.finishAction = { outcomes.append($0) }
        cancelling.cancel()

        #expect(outcomes == [.saved(connecting: false), .saved(connecting: true), .cancelled])
    }

    @Test("Duplicate opens the saved connection's copy; Export offers the saved connection")
    func duplicateAndExportUseTheSavedRecord() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        fixture.seed([connection])
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        var opened: [UUID] = []
        store.openEditorAction = { opened.append($0) }
        store.update { $0.host = "unsaved.example.com" }

        let duplicate = try #require(store.duplicateSavedConnection())
        #expect(opened == [duplicate.id])
        #expect(duplicate.id != connection.id)
        #expect(fixture.storage.loadConnection(id: duplicate.id)?.host == "db.example.com")

        store.requestExport()
        #expect(store.exportRequest?.connections.map(\.id) == [connection.id])
        #expect(store.exportRequest?.connections.first?.host == "db.example.com")
    }

    @Test("A new connection has no saved record to duplicate or export")
    func newConnectionHasNoSavedRecordActions() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = fixture.makeStore(.new(type: .postgresql, parsedURL: nil))
        var opened: [UUID] = []
        store.openEditorAction = { opened.append($0) }

        #expect(!store.canActOnSavedRecord)
        store.requestExport()
        #expect(store.exportRequest == nil)
        #expect(opened.isEmpty)
    }

    @Test("The shown tab keeps its facet; another tab opens at its first")
    func selectingAPaneKeepsItsFacet() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = fixture.makeStore(.new(type: .postgresql, parsedURL: nil))
        store.selectedFacet = .appearance

        store.select(.general)
        #expect(store.selectedFacet == .appearance)
        store.select(.advanced)
        #expect(store.selectedFacet == .startup)
    }

    @Test("Opening a facet by name scrolls its pane there and leaves the keyboard alone")
    func showingAFacetDoesNotMoveFocus() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = fixture.makeStore(.new(type: .postgresql, parsedURL: nil))

        store.show(.aiAndMCP)

        #expect(store.selectedPane == .safety)
        #expect(store.selectedFacet == .aiAndMCP)
        let request = try #require(store.focusRequest)
        #expect(request.facet == .aiAndMCP)
        #expect(!request.movesFocus)
        #expect(store.layout.facet(containing: request.row) == .aiAndMCP)
    }

    @Test("An invalid field is not an alert: Save already shows it in place")
    func saveErrorAlerts() {
        let issue = FieldIssue(facet: .general, row: .builtIn(.port), message: "Port", severity: .error)
        #expect(!ConnectionEditorPresentations.alertsSaveError(nil))
        #expect(!ConnectionEditorPresentations.alertsSaveError(.invalid(issue)))
        #expect(ConnectionEditorPresentations.alertsSaveError(.keychainWriteFailed))
        #expect(ConnectionEditorPresentations.alertsSaveError(.recordMissing))
    }

    @Test("A test result keeps the server only when it signed in")
    func testResultServer() {
        let server = PluginServerIdentity(product: "PostgreSQL", version: "16.4")
        #expect(ConnectionTestResult(succeeded: true, server: server).server == server)
        #expect(ConnectionTestResult(succeeded: false, server: server).server == nil)
    }

    @Test("The test summary names the server once, with its version")
    func testSummaryNamesTheServerOnce() {
        let success = ConnectionTestSuccess(
            serverName: ServerIdentityPresentation(PluginServerIdentity(product: "Snowflake", version: "9.3.1")).text,
            elapsedMilliseconds: 42,
            warning: nil
        )
        #expect(success.summary == "Connected to Snowflake 9.3.1 in 42 ms")
    }
}
