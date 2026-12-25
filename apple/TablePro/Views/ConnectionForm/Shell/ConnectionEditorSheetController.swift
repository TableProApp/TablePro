//
//  ConnectionEditorSheetController.swift
//  TablePro
//

import AppKit
import Combine
import os
import SwiftUI

// Where the editor opens. Never part of the request: one connection keeps one editor whatever facet asked for it.
enum ConnectionEditorFacetChoice: Equatable {
    case named(ConnectionFacet)
    // The facet of the first issue that blocks Save: what a connect refused over its own settings points at.
    case firstIssue
}

// A form row's label and value fit at the minimum width. The height stops short of a small screen's edges and, once
// the sheet has a window to hang on, of that window's bottom: a sheet longer than its window hangs past it. A window
// shorter than the minimum lowers it, since the panes scroll.
enum ConnectionEditorSheetSize {
    static let minimum = NSSize(width: 560, height: 480)
    static let ideal = NSSize(width: 640, height: 700)
    static let screenMargin: CGFloat = 80

    static func minimumContentSize(hostContentHeight: CGFloat? = nil) -> NSSize {
        NSSize(width: minimum.width, height: min(minimum.height, hostContentHeight ?? minimum.height))
    }

    static func idealContentSize(visibleHeight: CGFloat, hostContentHeight: CGFloat? = nil) -> NSSize {
        var height = min(ideal.height, visibleHeight - screenMargin)
        if let hostContentHeight {
            height = min(height, hostContentHeight)
        }
        return NSSize(width: ideal.width, height: max(minimumContentSize(hostContentHeight: hostContentHeight).height, height))
    }
}

// The connection editor as a sheet on the window that asked for it. A new connection starts at the engine step, or at
// the URL page for Import from URL, and moves on to the form in the same sheet; Back and the Type row's Change… return
// to the engine step. A profile made or edited from the form is a page too, and Back returns to the form. The registry
// keyed by request keeps one editor per connection: two would each save over the other.
@MainActor
final class ConnectionEditorSheetController: NSWindowController, NSWindowDelegate {
    enum Step: Equatable {
        case engine
        case url
        case form
        case profile
    }

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionEditorSheet")
    static var controllers: [ConnectionFormRequest: ConnectionEditorSheetController] = [:]

    let container: ConnectionEditorSheetContainer
    private let makeStore: @MainActor (ConnectionEditorStore.Request) -> ConnectionEditorStore
    private(set) var store: ConnectionEditorStore?
    private(set) var form: ConnectionEditorViewController?
    private(set) var step: Step = .engine
    private(set) weak var host: NSWindow?
    private var hostObservers: [NSObjectProtocol] = []
    private var storeObservation: AnyCancellable?
    private weak var formResponder: NSView?
    // The pages before the form live until the form shows, so Back and Import from URL again find what was typed.
    private var engineStepPage: (page: NSViewController, title: String)?
    private var urlStepPage: NSViewController?
    // Duplicate's copy, opened on the same window once this editor has closed.
    private(set) var followUp: ConnectionFormRequest?
    private(set) var hasEnded = false
    // What the profile page holds and would lose if it went away now.
    private(set) var hasProfileChanges = false
    // New Group and Rename Tag: the editor steps off its window while their sheet is up, then comes back.
    private var asideSheet: NSWindow?
    private var createdGroupId: UUID?

    // A new connection with no engine yet: the store is made once an engine or a URL is chosen.
    init(
        startingAt start: Step = .engine,
        newConnectionMaking makeStore: @escaping @MainActor (ConnectionEditorStore.Request) -> ConnectionEditorStore = {
            ConnectionEditorStore(request: $0)
        }
    ) {
        self.makeStore = makeStore
        let container = ConnectionEditorSheetContainer()
        self.container = container
        super.init(window: Self.makeSheetWindow(container))
        window?.delegate = self
        if start == .url {
            showURLStep()
        } else {
            showEngineStep(preselecting: nil)
        }
    }

    // The form at once: an edit, a team's copy, or a new connection whose engine or URL is already known.
    init(store: ConnectionEditorStore, facet: ConnectionEditorFacetChoice? = nil) {
        makeStore = { ConnectionEditorStore(request: $0) }
        let container = ConnectionEditorSheetContainer()
        self.container = container
        super.init(window: Self.makeSheetWindow(container))
        window?.delegate = self
        adopt(store, facet: facet)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ConnectionEditorSheetController does not support NSCoder init")
    }

    private static func makeSheetWindow(_ content: NSViewController) -> NSWindow {
        let window = NSWindow(contentViewController: content)
        window.identifier = NSUserInterfaceItemIdentifier(WindowIdentifier.connectionForm)
        // Closable so Cmd+W reaches windowShouldClose, which asks what Cancel asks.
        window.styleMask = [.titled, .closable, .resizable]
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.keepsKeyViewLoopCurrent()
        window.contentMinSize = ConnectionEditorSheetSize.minimum
        return window
    }

    var content: ConnectionEditorViewController? { form }
    var detail: ConnectionEditorDetailViewController? { form?.detail }
    var tabBar: ConnectionEditorPaneTabBar? { form?.tabBar }

    // MARK: - Presenting

    // An editor already open for the request comes forward, and moves only when the caller names where.
    static func present(_ request: ConnectionFormRequest, facet: ConnectionEditorFacetChoice? = nil) {
        if let existing = controllers[request] {
            existing.open(on: facet)
            existing.bringForward()
            return
        }
        guard let host = ConnectionEditorHost.resolve() ?? ConnectionEditorHost.welcome() else {
            logger.fault("No window to present the connection editor on")
            discard(request)
            return
        }
        present(request, facet: facet, on: host)
    }

    static func present(_ request: ConnectionFormRequest, facet: ConnectionEditorFacetChoice? = nil, on host: NSWindow) {
        let controller = make(for: request, facet: facet)
        controllers[request] = controller
        controller.begin(on: host)
    }

    private static func make(for request: ConnectionFormRequest, facet: ConnectionEditorFacetChoice?) -> ConnectionEditorSheetController {
        switch request {
        case .edit(let connectionId):
            return ConnectionEditorSheetController(store: ConnectionEditorStore(request: .edit(connectionId: connectionId)), facet: facet)
        case .create(let draftId):
            // Read once: consume removes the draft, so a second read would drop its parsed URL.
            let draft = ConnectionFormDraftStore.shared.consume(draftId)
            guard let draft, draft.type != nil || draft.parsedURL != nil else {
                return ConnectionEditorSheetController(startingAt: draft?.opensURLPage == true ? .url : .engine)
            }
            return ConnectionEditorSheetController(
                store: ConnectionEditorStore(request: .new(type: draft.type, parsedURL: draft.parsedURL)),
                facet: facet
            )
        case .editTeamCopy(let teamID, let itemID):
            let target = TeamCopyEditStage.shared.consume(teamID: teamID, itemID: itemID)
            return ConnectionEditorSheetController(store: ConnectionEditorStore(request: .editTeamCopy(target)), facet: facet)
        }
    }

    private static func discard(_ request: ConnectionFormRequest) {
        switch request {
        case .create(let draftId):
            _ = ConnectionFormDraftStore.shared.consume(draftId)
        case .editTeamCopy(let teamID, let itemID):
            _ = TeamCopyEditStage.shared.consume(teamID: teamID, itemID: itemID)
        case .edit:
            break
        }
    }

    // Welcome stays open while it holds an editor: closing it would take what was typed with it.
    static func isHosted(by window: NSWindow) -> Bool {
        controllers.values.contains { $0.host === window }
    }

    static var isPresentingOnWelcome: Bool {
        controllers.values.contains { controller in
            controller.host.map { AppLaunchCoordinator.isWelcomeWindow($0) } ?? false
        }
    }

    // The window that asked comes forward with the sheet. A window already showing a sheet gets this one once its own
    // ends, as AppKit queues a second sheet: one sheet at a time.
    func begin(on host: NSWindow) {
        self.host = host
        observe(host)
        bringForward()
        attachWhenFree()
    }

    private func attachWhenFree() {
        guard !hasEnded, asideSheet == nil, let host, let window, window.sheetParent == nil, host.attachedSheet == nil
        else { return }
        // The content's preferred size, not only the window's: AppKit sizes a sheet to it when the sheet begins.
        let hostHeight = host.contentLayoutRect.height
        let size = ConnectionEditorSheetSize.idealContentSize(
            visibleHeight: host.screen?.visibleFrame.height ?? ConnectionEditorSheetSize.ideal.height,
            hostContentHeight: hostHeight
        )
        window.contentMinSize = ConnectionEditorSheetSize.minimumContentSize(hostContentHeight: hostHeight)
        container.preferredContentSize = size
        window.setContentSize(size)
        host.beginSheet(window)
    }

    func bringForward() {
        guard let host else { return }
        if host.isMiniaturized {
            host.deminiaturize(nil)
        }
        host.makeKeyAndOrderFront(nil)
        if window?.sheetParent != nil {
            window?.makeKey()
        }
        AppActivationPolicyController.shared.activate()
    }

    private func observe(_ host: NSWindow) {
        removeHostObservers()
        let center = NotificationCenter.default
        hostObservers = [
            center.addObserver(forName: NSWindow.didEndSheetNotification, object: host, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.attachWhenFree() }
            },
            center.addObserver(forName: NSWindow.willCloseNotification, object: host, queue: .main) { [weak self] note in
                guard let closing = note.object as? NSWindow else { return }
                MainActor.assumeIsolated { self?.hostWillClose(closing) }
            },
        ]
    }

    private func removeHostObservers() {
        for observer in hostObservers {
            NotificationCenter.default.removeObserver(observer)
        }
        hostObservers = []
    }

    // A connection window closed from another window takes its sheet with it; the editor moves to Welcome with what
    // was typed. Welcome itself closing ends it.
    private func hostWillClose(_ closing: NSWindow) {
        guard !hasEnded else { return }
        removeHostObservers()
        // A New Group or Rename Tag sheet goes with its window; the editor comes back on Welcome without the change.
        if let sheet = asideSheet {
            sheet.sheetParent?.endSheet(sheet)
            asideSheet = nil
            createdGroupId = nil
        }
        if let window, window.sheetParent === closing {
            closing.endSheet(window)
        }
        host = nil
        guard !AppLaunchCoordinator.isWelcomeWindow(closing), let welcome = ConnectionEditorHost.welcome() else {
            end()
            return
        }
        begin(on: welcome)
    }

    // MARK: - New Group and Rename Tag

    func presentNewGroup() {
        guard canStepAside, let store else { return }
        let connectionId = store.connectionId
        let groups = ConnectionGroupPicker.choices(
            forConnection: connectionId,
            selected: nil,
            scope: .shared,
            groupStorage: .shared
        )
        createdGroupId = nil
        let sheetView = GroupEditorSheet(
            mode: .create(parentId: nil),
            groups: groups,
            onFinish: { [weak self] in self?.endNewGroup() }
        ) { [weak self] draft in
            let group = ConnectionScope.shared.placing(
                ConnectionGroup(name: draft.name, color: draft.color, iconName: draft.iconName, parentId: draft.parentId),
                forConnection: connectionId
            )
            try GroupStorage.shared.addGroup(group)
            self?.createdGroupId = group.id
        }
        stepAside(for: sheetView, title: String(localized: "New Group"))
    }

    private func endNewGroup() {
        guard asideSheet != nil else { return }
        if let createdGroupId, let store {
            store.tracking(store.binding(\.appearance.groupId), row: .builtIn(.group)).wrappedValue = createdGroupId
        }
        createdGroupId = nil
        stepBack()
    }

    // The renamed tag reaches the editor's tokens as a library change, as a rename in another window does.
    func presentRenameTag(_ tag: ConnectionTag) {
        guard canStepAside else { return }
        let sheetView = TagRenameSheet(name: tag.name, onFinish: { [weak self] in self?.stepBack() }) { name in
            try TagStorage.shared.updateTag(tag.id) { $0.name = name }
        }
        stepAside(for: sheetView, title: String(localized: "Rename Tag"))
    }

    private var canStepAside: Bool {
        guard asideSheet == nil, let host, let window else { return false }
        return window.sheetParent === host
    }

    // HIG Sheets: close the first sheet before showing the next, then show the first again. The editor keeps its window,
    // so its draft, pane and scroll come back as they were.
    private func stepAside(for content: some View, title: String) {
        guard canStepAside, let host, let window else { return }
        let hosting = NSHostingController(rootView: content)
        hosting.sizingOptions = .preferredContentSize
        let sheet = NSWindow(contentViewController: hosting)
        sheet.styleMask = [.titled]
        sheet.title = title
        sheet.isReleasedWhenClosed = false
        asideSheet = sheet
        host.endSheet(window)
        host.beginSheet(sheet)
    }

    private func stepBack() {
        guard let sheet = asideSheet else { return }
        if let parent = sheet.sheetParent {
            parent.endSheet(sheet)
        }
        asideSheet = nil
        attachWhenFree()
        bringForward()
    }

    // MARK: - Steps

    func open(on facet: ConnectionEditorFacetChoice?) {
        guard step == .form, window?.attachedSheet == nil, let store else { return }
        Self.select(facet, in: store)
        // Now, not on the store's next change: the sheet comes forward on this pane.
        form?.sync()
    }

    // A named facet opens its pane scrolled to it; the first issue opens its pane at the field, which takes the keyboard.
    private static func select(_ facet: ConnectionEditorFacetChoice?, in store: ConnectionEditorStore) {
        guard let facet, !store.isRecordMissing else { return }
        switch facet {
        case .named(let facet):
            guard store.layout.facetIDs.contains(facet) else { return }
            store.show(facet)
        case .firstIssue:
            guard let issue = store.firstBlockingIssue else { return }
            store.focus(on: issue)
        }
    }

    private func adopt(_ store: ConnectionEditorStore, facet: ConnectionEditorFacetChoice? = nil) {
        self.store = store
        // Before the form loads, so the first pane built is the one shown.
        Self.select(facet, in: store)
        let form = ConnectionEditorViewController(
            store: store,
            onBack: store.isNew ? { [weak self] in self?.goBack() } : nil
        )
        form.onCloseDeclined = { [weak self] in self?.followUp = nil }
        self.form = form
        store.window = window
        store.finishAction = { [weak self] _ in self?.finish() }
        store.openEditorAction = { [weak self] id in self?.replace(with: .edit(connectionId: id)) }
        store.newGroupAction = { [weak self] in self?.presentNewGroup() }
        store.renameTagAction = { [weak self] in self?.presentRenameTag($0) }
        storeObservation = store.onMainActorChange { [weak self] in
            self?.syncStep()
        }
        showForm()
    }

    private func showEngineStep(preselecting type: DatabaseType?) {
        rememberFormResponder()
        let purpose: ConnectionEngineStep.Purpose = (store?.isNew ?? true) ? .newConnection : .changeType
        step = .engine
        let page = Self.hosting(ConnectionEngineStep(
            purpose: purpose,
            initialType: type,
            onContinue: { [weak self] in self?.engineChosen($0) },
            onUseURL: { [weak self] in self?.useURL($0) },
            onImportFromURL: { [weak self] in self?.showURLStep() },
            onCancel: { [weak self] in self?.cancelEngineStep() }
        ))
        engineStepPage = (page, purpose.title)
        container.show(page, title: purpose.title)
    }

    // Import from URL is a page of this sheet, never a sheet on it: one sheet at a time.
    func showURLStep() {
        rememberFormResponder()
        step = .url
        let page = urlStepPage ?? Self.hosting(ConnectionURLStep(
            onContinue: { [weak self] in self?.useURL($0) },
            onBack: { [weak self] in self?.backFromURLStep() },
            onCancel: { [weak self] in self?.cancelEngineStep() }
        ))
        urlStepPage = page
        container.show(page, title: String(localized: "Import from URL"))
    }

    func backFromURLStep() {
        guard step == .url else { return }
        guard let engineStepPage else {
            showEngineStep(preselecting: store?.draft.type)
            return
        }
        step = .engine
        container.show(engineStepPage.page, title: engineStepPage.title)
    }

    // New Profile, Edit Profile and Save These as a Profile, as a page of this sheet. The form keeps its draft, pane and
    // scroll under it.
    private func showProfileStep(_ page: ConnectionEditorStore.ProfilePage, of store: ConnectionEditorStore) {
        rememberFormResponder()
        step = .profile
        hasProfileChanges = false
        let host = ProfileEditorPage(
            goBack: { [weak self] in self?.goBackFromProfile() },
            onChangesUpdate: { [weak self] in self?.updateProfileChanges($0) }
        )
        container.show(Self.hosting(ConnectionProfileStep(page: page, store: store, host: host)), title: page.title)
    }

    func updateProfileChanges(_ hasChanges: Bool) {
        guard step == .profile else { return }
        hasProfileChanges = hasChanges
    }

    // Back, Escape and Cmd+W leave the profile page. Back doesn't say it drops what was typed, so it asks first.
    func goBackFromProfile(
        confirmDiscard: @escaping @MainActor (NSWindow?) async -> Bool = ConnectionEditorSheetController.confirmDiscardingProfile
    ) {
        guard step == .profile, window?.attachedSheet == nil else { return }
        guard hasProfileChanges else {
            leaveProfileStep()
            return
        }
        Task { [weak self] in
            guard await confirmDiscard(self?.window) else { return }
            self?.leaveProfileStep()
        }
    }

    private func leaveProfileStep() {
        guard step == .profile, let store else { return }
        store.closeProfilePage()
        syncStep()
    }

    static func confirmDiscardingProfile(in window: NSWindow?) async -> Bool {
        await AlertHelper.confirmLoss(
            title: String(localized: "Discard Changes?"),
            message: String(localized: "The changes to this profile aren't saved."),
            confirmButton: String(localized: "Discard Changes"),
            window: window
        )
    }

    // The sheet sizes itself; a step fills it.
    private static func hosting(_ view: some View) -> NSViewController {
        let host = NSHostingController(rootView: view)
        host.sizingOptions = []
        if #available(macOS 14.0, *) {
            host.sceneBridgingOptions = []
        }
        return host
    }

    private func showForm() {
        guard let form, let store else { return }
        step = .form
        hasProfileChanges = false
        engineStepPage = nil
        urlStepPage = nil
        container.show(form, title: store.windowTitle)
        restoreFormResponder()
    }

    // The Type row's Change… raises a flag and a profile command names a page; the step answers them.
    private func syncStep() {
        guard let store, !hasEnded else { return }
        if store.isChoosingType, step == .form {
            showEngineStep(preselecting: store.draft.type)
        } else if let page = store.profilePage, step == .form {
            showProfileStep(page, of: store)
        } else if store.profilePage == nil, step == .profile {
            showForm()
        } else if step == .form, container.title != store.windowTitle {
            container.title = store.windowTitle
        }
    }

    func goBack() {
        guard let store, step == .form else { return }
        store.isChoosingType = true
        showEngineStep(preselecting: store.draft.type)
    }

    // The first engine makes the store; a later one retypes the draft, which asks before it drops anything.
    func engineChosen(_ type: DatabaseType) {
        guard let store else {
            adopt(makeStore(.new(type: type, parsedURL: nil)))
            return
        }
        showForm()
        store.requestRetype(to: type)
    }

    func useURL(_ parsed: ParsedConnectionURL) {
        guard let store else {
            adopt(makeStore(.new(type: nil, parsedURL: parsed)))
            return
        }
        store.isChoosingType = false
        showForm()
        store.applyParsedURL(parsed)
    }

    // A new connection's steps come before its form, so Cancel ends the editor, asking first when the form holds
    // changes. An edit's Change… only leaves the step.
    func cancelEngineStep() {
        guard let store, let form else {
            end()
            return
        }
        if store.isNew {
            form.requestClose()
        } else {
            store.isChoosingType = false
            showForm()
        }
    }

    private func rememberFormResponder() {
        guard step == .form, let responder = window?.firstResponder else { return }
        if let editor = responder as? NSTextView, editor.isFieldEditor {
            formResponder = editor.delegate as? NSView
        } else {
            formResponder = responder as? NSView
        }
    }

    private func restoreFormResponder() {
        guard let window, let responder = formResponder else { return }
        formResponder = nil
        if responder.window === window {
            window.makeFirstResponder(responder)
        }
    }

    // MARK: - Ending

    // One sheet at a time: the copy's editor opens once this one has closed, through its close question if it holds
    // changes.
    private func replace(with request: ConnectionFormRequest) {
        followUp = request
        form?.requestClose()
    }

    private func finish() {
        let next = followUp
        let lastHost = host
        end()
        if let next, let lastHost {
            if let existing = Self.controllers[next] {
                existing.bringForward()
            } else {
                Self.present(next, on: lastHost)
            }
        }
    }

    // Reaps what a running test staged; the editor is done after this.
    func end() {
        guard !hasEnded else { return }
        hasEnded = true
        removeHostObservers()
        storeObservation = nil
        form?.teardown()
        if let window {
            if let parent = window.sheetParent {
                parent.endSheet(window)
            } else {
                window.orderOut(nil)
            }
        }
        Self.controllers = Self.controllers.filter { $0.value !== self }
        // Released on the next turn: the button that ended the editor is still running inside it.
        let retained = self
        Task { @MainActor in
            withExtendedLifetime(retained) {}
        }
    }

    // Cmd+W asks what Cancel asks; the sheet ends only through end().
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        requestClose()
        return false
    }

    func windowWillClose(_ notification: Notification) {
        end()
    }
}
