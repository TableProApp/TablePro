//
//  MainSplitViewController.swift
//  TablePro
//
//  NSSplitViewController replacing NavigationSplitView for native sidebar/inspector.
//  Owns session state, manages three panes (sidebar, detail, inspector), and
//  serves as window.contentViewController so .toggleSidebar and
//  .sidebarTrackingSeparator work via the responder chain.
//

import AppKit
import Combine
import os
import SwiftUI

@MainActor
internal final class MainSplitViewController: NSSplitViewController {
    nonisolated private static let lifecycleLogger = Logger(subsystem: "com.TablePro", category: "NativeTabLifecycle")

    // MARK: - Payload & Session

    let workspaces = ConnectionWorkspaceRegistry()

    var payload: EditorTabPayload? { workspaces.selected?.payload }

    var payloadConnection: DatabaseConnection? {
        get { workspaces.selected?.payloadConnection }
        set { workspaces.selected?.payloadConnection = newValue }
    }

    private var currentSession: ConnectionSession? {
        get { workspaces.selected?.session }
        set { workspaces.selected?.session = newValue }
    }

    private var sessionState: SessionStateFactory.SessionState? {
        get { workspaces.selected?.sessionState }
        set { workspaces.selected?.sessionState = newValue }
    }

    var autoConnect: Bool { workspaces.selected?.autoConnect ?? false }

    var attemptToken: UUID? {
        get { workspaces.selected?.attemptToken }
        set { workspaces.selected?.attemptToken = newValue }
    }

    var phase: ConnectionWindowPhase {
        get { workspaces.selected?.phase ?? .idle }
        set {
            guard let connectionId = workspaces.selectedConnectionId else { return }
            transition(to: newValue, for: connectionId)
        }
    }

    var windowTitle: String {
        didSet {
            let sanitized = WindowTitleResolver.sanitizeTitle(previous: oldValue, candidate: windowTitle)
            if sanitized != windowTitle {
                windowTitle = sanitized
            }
            view.window?.title = windowTitle
        }
    }

    var windowSubtitle: String {
        didSet { view.window?.subtitle = windowSubtitle }
    }

    var windowRepresentedURL: URL? {
        didSet { view.window?.representedURL = windowRepresentedURL }
    }

    // MARK: - Split View Items

    internal private(set) var sidebarSplitItem: NSSplitViewItem!
    private var detailSplitItem: NSSplitViewItem!
    internal private(set) var inspectorSplitItem: NSSplitViewItem!

    private var navigationSidebar: NavigationSidebarViewController!
    internal private(set) var detailPaneHost: WorkspacePaneHost!
    internal private(set) var inspectorPaneHost: WorkspacePaneHost!

    weak var observedTrailingPaneState: TrailingPaneState?
    var trailingSurfaceCancellable: AnyCancellable?
    var inspectorCollapseCancellable: AnyCancellable?

    private weak var observedDatabaseState: ConnectionToolbarState?
    private var databaseTitleCancellable: AnyCancellable?
    private var activityPresenceCancellable: AnyCancellable?

    var confirmDeleteConversation: @MainActor (String, NSWindow?) async -> Bool = { title, window in
        await AlertHelper.confirm(
            title: title.isEmpty
                ? String(localized: "Delete This Conversation?")
                : String(format: String(localized: "Delete “%@”?"), title),
            message: String(localized: "The conversation is deleted from this Mac. This cannot be undone."),
            confirmButton: String(localized: "Delete"),
            window: window
        )
    }

    var confirmClearConversations: @MainActor (NSWindow?) async -> Bool = { window in
        await AlertHelper.confirm(
            title: String(localized: "Clear All Conversations?"),
            message: String(localized: "Every conversation is deleted from this Mac."),
            confirmButton: String(localized: "Clear"),
            window: window
        )
    }

    // Read when the strip shows or hides. Replaced under test, so both paths run on any Mac.
    var reducesMotion: () -> Bool = { MotionAccessibility.systemReduceMotion }

    // One bar per window, at the top of the content column, showing the selected connection's strip.
    let tabBar = EditorTabBarController()
    let connectionNotices = ConnectionNoticesController()
    internal private(set) var tabBarHost: SplitItemTopBar!

    // One bar per window, at the top of the trailing pane, showing the header of the surface it shows.
    let trailingPaneBar = TrailingPaneBarController()

    // Shows the bar over a single tab while it is renamed or another window's tab is dragged over this one.
    var tabBarHolds: Set<EditorTabBarHold> = []

    var hostsDetachedTab = false

    // MARK: - Panel Layout State

    private var splitAutosaveName: NSSplitView.AutosaveName? {
        SplitViewAutosaveName.current(SplitViewAutosaveName.base)
    }

    // MARK: - Switcher Surfaces

    let quickSwitcherPanel = QuickSwitcherPanelController()

    lazy var switcherPresenter = ToolbarSwitcherPresenter(panelController: quickSwitcherPanel)

    lazy var recentTabSwitcher = RecentTabSwitcherController(presenter: quickSwitcherPanel)

    // MARK: - Toolbar

    internal var toolbarOwner: MainWindowToolbar?

    private weak var lastActiveCoordinator: MainContentCoordinator?

    // MARK: - Observers

    private var connectionStatusCancellable: AnyCancellable?
    private var railVisibilityCancellable: AnyCancellable?
    private var tabBarVisibilityCancellable: AnyCancellable?
    private var connectionUpdatedCancellable: AnyCancellable?
    private var aiAvailabilityCancellable: AnyCancellable?

    // MARK: - Init

    init(
        payload: EditorTabPayload?,
        sessionState: SessionStateFactory.SessionState?,
        autoConnect: Bool = false,
        adopting workspace: ConnectionWorkspace? = nil
    ) {
        self.windowTitle = ""
        self.windowSubtitle = ""

        super.init(nibName: nil, bundle: nil)

        if let workspace {
            workspace.panes.invalidate()
            workspaces.insert(workspace)
        } else {
            adoptWorkspace(payload: payload, autoConnect: autoConnect)
        }

        applyWindowTitle()
    }

    @discardableResult
    internal func adoptWorkspace(payload: EditorTabPayload?, autoConnect: Bool) -> ConnectionWorkspace? {
        var resolvedSession: ConnectionSession?
        if let connectionId = payload?.connectionId {
            resolvedSession = DatabaseManager.shared.activeSessions[connectionId]
        } else if let currentId = DatabaseManager.shared.lastActiveSessionId {
            resolvedSession = DatabaseManager.shared.activeSessions[currentId]
        }

        guard let connectionId = payload?.connectionId ?? resolvedSession?.connection.id else { return nil }

        if let existing = workspaces.workspace(for: connectionId) {
            workspaces.select(connectionId)
            return existing
        }

        let resolvedConnection = DatabaseManager.shared.activeSessions[connectionId]?.connection
            ?? ConnectionStorage.shared.loadConnections().first { $0.id == connectionId }

        let agentSessions = AgentSessionRegistry.shared
        var state: SessionStateFactory.SessionState?
        var panelState: TrailingPaneState?
        if let session = resolvedSession {
            panelState = TrailingPaneState(connectionId: session.connection.id, sessionRegistry: agentSessions)
            if let payloadId = payload?.id,
               let pending = SessionStateFactory.consumePending(for: payloadId) {
                state = pending
                Self.lifecycleLogger.info(
                    "[open] MainSplitVC.adoptWorkspace consumed pending payloadId=\(payloadId, privacy: .public)"
                )
            } else {
                state = SessionStateFactory.create(connection: session.connection, payload: payload)
            }
        }

        let phase = ConnectionWindowPhaseMachine.onSessionChanged(
            phase: resolvedSession == nil ? .idle : .connecting,
            session: ConnectionSessionSnapshot(
                exists: resolvedSession != nil,
                hasDriver: resolvedSession?.driver != nil,
                endReason: DatabaseManager.shared.disconnectReason(for: connectionId),
                liveness: resolvedSession?.liveness ?? .live
            ),
            ownsAttempt: false
        )

        let workspace = ConnectionWorkspace(
            connectionId: connectionId,
            payload: payload,
            autoConnect: autoConnect,
            payloadConnection: resolvedConnection,
            session: resolvedSession,
            sessionState: state,
            trailingPaneState: panelState,
            phase: phase,
            agentSessions: agentSessions
        )
        let adopted = workspaces.insert(workspace)

        if isViewLoaded, view.window != nil {
            startActivationConnectIfNeeded()
        }
        return adopted
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("MainSplitViewController does not support NSCoder init")
    }

    // MARK: - Lifecycle

    override func viewDidLoad() {
        super.viewDidLoad()

        splitView.dividerStyle = .thin
        splitView.isVertical = true

        navigationSidebar = NavigationSidebarViewController()
        navigationSidebar.railController.host = self
        navigationSidebar.railController.onLayoutChange = { [weak self] _ in
            self?.navigationSidebar.applyRailLayout()
            self?.recomputeWindowMinSize()
        }
        navigationSidebar.onRailWidthChange = { [weak self] in
            self?.recomputeWindowMinSize()
        }
        navigationSidebar.objectBrowser.onNavigatorSelection = { [weak self] navigator in
            self?.setNavigator(navigator)
        }
        navigationSidebar.objectBrowser.fillCreationMenu = { [weak self] menu, navigator in
            self?.fillSidebarCreationMenu(menu, for: navigator)
        }
        sidebarSplitItem = NSSplitViewItem(sidebarWithViewController: navigationSidebar)
        sidebarSplitItem.canCollapse = true
        sidebarSplitItem.minimumThickness = Self.resolveSidebarMinimumThickness(railAllowance: 0)
        sidebarSplitItem.maximumThickness = Self.resolveSidebarMaximumThickness(railAllowance: 0)
        addSplitViewItem(sidebarSplitItem)

        detailPaneHost = WorkspacePaneHost()
        detailPaneHost.installBackdrop(DetailColumnBackdrop.makeView())
        connectionNotices.onCancelRecovery = { [weak self] in self?.cancelRecovery(for: $0) }
        connectionNotices.onVisibilityChange = { [weak self] in self?.tabBarHost?.setLowerBarHidden(!$0) }
        tabBarHost = SplitItemTopBar(
            content: detailPaneHost,
            bar: tabBar,
            lowerBar: connectionNotices,
            backdrop: Self.stackedTabBarBackdrop
        ) {
            NSSplitViewItem(viewController: $0)
        }
        tabBarHost.setHidden(true, animated: false)
        detailSplitItem = tabBarHost.item
        detailSplitItem.minimumThickness = Self.resolveDetailMinimumThickness(for: payload?.tabType)
        detailSplitItem.holdingPriority = .defaultLow
        addSplitViewItem(detailSplitItem)

        inspectorPaneHost = WorkspacePaneHost()
        inspectorPaneHost.installBackdrop(SplitItemBackdrop.makeView())
        inspectorSplitItem = SplitItemTopBar(content: inspectorPaneHost, bar: trailingPaneBar, blendsIntoItem: true) {
            NSSplitViewItem(inspectorWithViewController: $0)
        }.item
        inspectorSplitItem.canCollapse = true
        inspectorSplitItem.minimumThickness = Self.inspectorMinThickness
        inspectorSplitItem.maximumThickness = NSSplitViewItem.unspecifiedDimension
        inspectorSplitItem.isCollapsed = true
        addSplitViewItem(inspectorSplitItem)
        // `collapsed` is KVO compliant and follows a divider drag and the autosave restore too.
        inspectorCollapseCancellable = inspectorSplitItem.publisher(for: \.isCollapsed)
            .removeDuplicates()
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.syncInspectorVisibility() }

        navigationSidebar.railController.onEntryCountChange = { [weak self] count in
            self?.applyRailVisibility(workspaceCount: count)
        }

        workspaces.onSelectionChange = { [weak self] _ in
            self?.applySelectedWorkspace()
            SessionRecoveryTracker.sync()
        }

        workspaces.onMembershipChange = { [weak self] in
            self?.recentTabSwitcher.cancel()
            AppEvents.shared.connectionWindowsChanged.send()
            // A Not Connected entry joins or leaves without a phase transition to record it.
            SessionRecoveryTracker.sync()
        }

        splitView.autosaveName = splitAutosaveName
        syncSelectedPanes()
        showSelectedPanes()
        applyPaneChrome()
    }

    override func splitViewDidResizeSubviews(_ notification: Notification) {
        super.splitViewDidResizeSubviews(notification)
        recomputeWindowMinSize()
    }

    // AppKit recalculates the key view loop only after a subview is added or removed, so a window whose views all
    // exist at first show, as one with the connections strip shown does, had no loop and Tab from it reached nothing.
    override func viewDidAppear() {
        super.viewDidAppear()
        view.window?.recalculateKeyViewLoop()
    }

    override func viewWillAppear() {
        super.viewWillAppear()
        guard let window = view.window else { return }

        window.title = windowTitle
        window.subtitle = windowSubtitle
        window.representedURL = windowRepresentedURL

        if let sessionState {
            sessionState.coordinator.trailingPaneProxy = self
            sessionState.coordinator.splitViewController = self
        }
        pointToolbar(at: sessionState?.coordinator)

        if let currentSession, sessionState != nil {
            navigationSidebar.objectBrowser.updateSidebarState(
                SharedSidebarState.forConnection(currentSession.connection.id)
            )
        }

        installObservers()
        recomputeWindowMinSize()
        startActivationConnectIfNeeded()
    }

    override func viewDidDisappear() {
        super.viewDidDisappear()
        removeObservers()
    }

    // MARK: - Observers

    private func installObservers() {
        guard connectionStatusCancellable == nil else { return }
        connectionStatusCancellable = AppEvents.shared.connectionStatusChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.handleConnectionStatusChange()
            }
        railVisibilityCancellable = AppEvents.shared.workspaceRailVisibilityChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.applyRailVisibility(workspaceCount: WorkspaceRailStore.entries.count)
            }
        tabBarVisibilityCancellable = AppEvents.shared.editorTabBarVisibilityChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.applyTabStripVisibility()
            }
        connectionUpdatedCancellable = AppEvents.shared.connectionUpdated
            .receive(on: RunLoop.main)
            .sink { [weak self] changedId in
                self?.handleConnectionRecordChange(changedId)
            }
        aiAvailabilityCancellable = AppEvents.shared.aiSettingsChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] in
                self?.reconcileTrailingSurfaceAvailability()
            }
        handleConnectionStatusChange()
        applyRailVisibility(workspaceCount: WorkspaceRailStore.entries.count)
    }

    private func removeObservers() {
        connectionStatusCancellable = nil
        railVisibilityCancellable = nil
        tabBarVisibilityCancellable = nil
        connectionUpdatedCancellable = nil
    }

    private func handleConnectionRecordChange(_ changedId: UUID?) {
        let stored = ConnectionStorage.shared.loadConnections()
        var repaint = false
        for workspace in workspaces.workspaces {
            let connectionId = workspace.connectionId
            guard changedId == nil || changedId == connectionId else { continue }
            guard let record = stored.first(where: { $0.id == connectionId })
                ?? DatabaseManager.shared.activeSessions[connectionId]?.connection else { continue }
            let previousType = workspace.payloadConnection?.type
            workspace.payloadConnection = record
            workspace.sessionState?.toolbarState.update(from: record)
            let settled = ConnectionWindowPhaseMachine.onConnectionRecordChanged(
                phase: workspace.phase,
                databaseTypeChanged: previousType != record.type
            )
            if settled != workspace.phase {
                transition(to: settled, for: connectionId)
            }
            refreshPanes(of: workspace)
            if workspaces.selectedConnectionId == connectionId { repaint = true }
        }
        guard repaint else { return }
        applyWindowTitle()
        toolbarOwner?.refreshContext()
    }

    // MARK: - Toolbar

    func pointToolbar(at coordinator: MainContentCoordinator?) {
        guard let window = view.window else { return }
        let owner = toolbarOwner ?? MainWindowToolbar()
        if toolbarOwner == nil { observeActivityPresence(of: owner.managedToolbar) }
        toolbarOwner = owner
        owner.windowController = self
        owner.repoint(to: coordinator)
        guard window.toolbar !== owner.managedToolbar else { return }
        window.toolbar = owner.managedToolbar
        owner.reconcileDebugItems()
        owner.refreshContext(forcing: true)
    }

    func invalidateToolbar() {
        toolbarOwner?.invalidate()
        toolbarOwner = nil
        activityPresenceCancellable = nil
        if isViewLoaded { view.window?.toolbar = nil }
    }

    // MARK: - Connection Status

    private func handleConnectionStatusChange() {
        for workspace in workspaces.workspaces {
            reconcileStatus(of: workspace)
        }
        // A recovery attempt or a database switch changes no phase, and the activity area reads the status only when validated.
        toolbarOwner?.managedToolbar.validateVisibleItems()
    }

    private func reconcileStatus(of workspace: ConnectionWorkspace) {
        let sid = workspace.connectionId
        let session = DatabaseManager.shared.activeSessions[sid]
        let snapshot = ConnectionSessionSnapshot(
            exists: session != nil,
            hasDriver: session?.driver != nil,
            endReason: DatabaseManager.shared.disconnectReason(for: sid),
            wasDisconnectedByUser: DatabaseManager.shared.wasDisconnectedByUser(sid),
            liveness: session?.liveness ?? .live
        )
        let nextPhase = ConnectionWindowPhaseMachine.onSessionChanged(
            phase: workspace.phase,
            session: snapshot,
            ownsAttempt: workspace.attemptToken != nil
        )
        if nextPhase == .connected, let session {
            let drawsTheSame = workspace.session?.isContentViewEquivalent(to: session) ?? false
            if !drawsTheSame || workspace.phase != nextPhase {
                adoptSession(session, into: workspace)
            }
        } else if workspace.phase == .connected, nextPhase != .connected, !snapshot.exists {
            releaseSession(workspace)
        }

        transition(to: nextPhase, for: sid)
    }

    private func adoptSession(_ session: ConnectionSession, into workspace: ConnectionWorkspace) {
        workspace.session = session

        if workspace.trailingPaneState == nil {
            workspace.trailingPaneState = TrailingPaneState(
                connectionId: session.connection.id,
                sessionRegistry: workspace.agentSessions
            )
        }
        if workspace.sessionState == nil {
            let state = SessionStateFactory.create(connection: session.connection, payload: workspace.payload)
            workspace.sessionState = state
            state.coordinator.trailingPaneProxy = self
            state.coordinator.splitViewController = self
            if workspaces.selectedConnectionId == workspace.connectionId {
                pointToolbar(at: state.coordinator)
            }
        }
        workspace.drainPendingPayloads()
    }

    private func releaseSession(_ workspace: ConnectionWorkspace) {
        Self.lifecycleLogger.info(
            "[close] MainSplitVC session removed connId=\(workspace.connectionId, privacy: .public)"
        )
        workspace.trailingPaneState?.teardown()
        workspace.trailingPaneState = nil
        let releasedCoordinator = workspace.sessionState?.coordinator
        workspace.sessionState?.coordinator.teardown(endsTabSession: false)
        workspace.sessionState = nil
        workspace.session = nil
        workspace.retireFoundingPayload()
        if let releasedCoordinator, toolbarOwner?.coordinator === releasedCoordinator {
            toolbarOwner?.repoint(to: nil)
        }
        if isShowing(workspace) {
            navigationSidebar.objectBrowser.updateSidebarState(nil)
        }
    }

    internal func applySelectedWorkspace() {
        // Only the selected connection gets the real windowDidBecomeKey, so a switch hands key status over itself.
        // Each coordinator is asked, not `lastActiveCoordinator`: the window made its first connection key without a switch.
        let incoming = workspaces.selected?.sessionState?.coordinator
        var handedOffKey = false
        for workspace in workspaces.workspaces {
            guard let coordinator = workspace.sessionState?.coordinator,
                  coordinator !== incoming,
                  coordinator.isKeyWindow else { continue }
            coordinator.handleWindowDidResignKey()
            handedOffKey = true
        }
        // Handed over, never invented: marking a connection key in a background window ran its deferred restore load unseen.
        if lastActiveCoordinator !== incoming {
            if handedOffKey || view.window?.isKeyWindow == true {
                incoming?.handleWindowDidBecomeKey()
            }
            lastActiveCoordinator = incoming
        }

        let coordinator = workspaces.selected?.sessionState?.coordinator
        coordinator?.trailingPaneProxy = self
        coordinator?.splitViewController = self
        pointToolbar(at: coordinator)

        let detailHeldKeyboard = detailPaneHoldsKeyboard
        syncSelectedPanes()
        showSelectedPanes()
        keepKeyboardInDetailPane(detailHeldKeyboard: detailHeldKeyboard)

        applyDetailMinimumThicknessForSelection()
        applyPaneChrome()
        applyWindowTitle()

        navigationSidebar?.railController.refreshSelection()
        syncFrontmostTabManager()

        toolbarOwner?.refreshContext()
        // Two coordinator-less workspaces repoint from nothing to nothing, so the record-backed items re-read here.
        toolbarOwner?.managedToolbar.validateVisibleItems()
    }

    private func applyPhase() {
        syncSelectedPanes()
        applyPaneChrome()
        applyWindowTitle()
        syncFrontmostTabManager()
        SessionRecoveryTracker.sync()
    }

    // Repainted on every phase change, or a window kept the name of a table it stopped showing when its session went.
    internal func applyWindowTitle() {
        followDatabase(of: sessionState?.coordinator.toolbarState)
        let resolved = WindowTitleResolver.resolveWindow(
            pane: currentPane,
            connection: paneConnection,
            databaseName: displayedDatabaseName,
            toolbarNamesDatabase: toolbarNamesDatabase(for: paneConnection),
            tab: sessionState?.tabManager.selectedTab,
            hasTabs: !(sessionState?.tabManager.visibleTabs.isEmpty ?? true),
            queryLanguageName: paneConnection.map { PluginManager.shared.queryLanguageName(for: $0.type) } ?? nil,
            terminalPlace: sessionState?.coordinator.selectedTerminalPlace
        )
        windowTitle = resolved.title
        windowSubtitle = resolved.subtitle
        windowRepresentedURL = resolved.representedURL
    }

    internal func toolbarNamesDatabase(for connection: DatabaseConnection?) -> Bool {
        guard let connection, Self.showsActivityArea(in: toolbarOwner?.managedToolbar) else { return false }
        return ToolbarActivity.namesDatabase(for: connection.type)
    }

    // The window subtitle leaves the database to the activity area, so it takes it back while the area is gone: the
    // toolbar hidden, or the area taken out of it.
    internal static func showsActivityArea(in toolbar: NSToolbar?) -> Bool {
        guard let toolbar, toolbar.isVisible else { return false }
        return toolbar.items.contains { $0.itemIdentifier == MainWindowToolbar.activity }
    }

    private func observeActivityPresence(of toolbar: NSToolbar) {
        let center = NotificationCenter.default
        let itemChanges = Publishers.Merge(
            center.publisher(for: NSToolbar.willAddItemNotification, object: toolbar),
            center.publisher(for: NSToolbar.didRemoveItemNotification, object: toolbar)
        )
        .filter { ($0.userInfo?["item"] as? NSToolbarItem)?.itemIdentifier == MainWindowToolbar.activity }
        .map { _ in () }
        activityPresenceCancellable = toolbar.publisher(for: \.isVisible)
            .dropFirst()
            .map { _ in () }
            .merge(with: itemChanges)
            // An added item reaches `items` only after its notification.
            .receive(on: RunLoop.main)
            .sink { [weak self] in self?.applyWindowTitle() }
    }

    // The session's database once it has one, so a switch reaches the subtitle; the record's until then.
    private var displayedDatabaseName: String? {
        if let current = sessionState?.coordinator.toolbarState.currentDatabase, !current.isEmpty { return current }
        return paneConnection?.database
    }

    // `@Published` announces before it stores, so the title is read on the next turn.
    private func followDatabase(of state: ConnectionToolbarState?) {
        guard state !== observedDatabaseState else { return }
        observedDatabaseState = state
        databaseTitleCancellable = state?.$currentDatabase
            .dropFirst()
            .removeDuplicates()
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.applyWindowTitle()
            }
    }

    internal func transition(to next: ConnectionWindowPhase) {
        phase = next
    }

    internal func transition(to next: ConnectionWindowPhase, for connectionId: UUID) {
        guard let workspace = workspaces.workspace(for: connectionId) else { return }
        let phaseChanged = workspace.phase != next
        workspace.phase = next
        if case .unavailable = next {
            workspace.dropPendingMoves(reason: "connection unavailable")
        }
        syncPanes(of: workspace)
        if workspaces.selectedConnectionId == connectionId {
            showSelectedContentPanes()
            showSelectedTrailingPane()
        }
        syncFrontmostTabManager()
        moveServerShellToTab(of: workspace)
        guard phaseChanged else { return }
        // The user ended the connection, and the shell on its server with it.
        if next == .unavailable(.disconnectedByUser) {
            workspace.serverShell.close()
        }
        if workspaces.selectedConnectionId == connectionId {
            applyPaneChrome()
            applyWindowTitle()
            // A coordinator-less workspace answers the toolbar from its record; validation is how items re-read.
            toolbarOwner?.managedToolbar.validateVisibleItems()
        }
        SessionRecoveryTracker.sync()
        // The rail, Welcome and the switcher read the phase too, and nothing else tells them it moved.
        AppEvents.shared.connectionPhaseChanged.send(connectionId)
    }

    internal func refreshFromActiveSessions() {
        handleConnectionStatusChange()
    }

    internal func markWindowClosing() {
        switcherPresenter.dismiss()
        for workspace in workspaces.workspaces {
            workspace.phase = ConnectionWindowPhaseMachine.onWindowClosing(phase: workspace.phase)
        }
        applyPhase()
    }

    // MARK: - Pane Construction

    private func refreshPanes(of workspace: ConnectionWorkspace) {
        workspace.panes.sidebar.rootView = AnyView(buildSidebarView(for: workspace).onSplitItem())
        workspace.panes.detail.rootView = AnyView(buildDetailView(for: workspace))
        refreshTrailingPanes(of: workspace)
        refreshTabStripPane(of: workspace)
        workspace.panes.markRendered(workspace.paneRenderKey)
        guard isShowing(workspace) else { return }
        bindSidebarChrome(to: workspace)
    }

    func syncPanes(of workspace: ConnectionWorkspace) {
        guard workspace.paneRenderKey != workspace.panes.renderedKey else { return }
        refreshPanes(of: workspace)
    }

    private func syncSelectedPanes() {
        guard let selected = workspaces.selected else { return }
        syncPanes(of: selected)
    }

    private func showSelectedPanes() {
        showSelectedContentPanes()
        showSelectedTrailingPane()
        showSelectedTabStrip()
        if let selected = workspaces.selected { bindSidebarChrome(to: selected) }
    }

    // The only place panes are parented (#2545).
    func showSelectedContentPanes() {
        let selected = workspaces.selected
        navigationSidebar?.objectBrowser.show(selected.map { $0.panes.sidebar })
        detailPaneHost?.show(selected.map { $0.panes.detail })
        if let selected { clearShownTabMark(of: selected) }
    }

    // A result that finished behind another connection marked the selected tab; it is in view now.
    private func clearShownTabMark(of workspace: ConnectionWorkspace) {
        guard workspace.resolvedPane == .content,
              let tabManager = workspace.sessionState?.tabManager,
              let tabId = tabManager.selectedTabId
        else { return }
        OperationUnseenMarker.clear(tabId: tabId, in: tabManager)
    }

    private func bindSidebarChrome(to workspace: ConnectionWorkspace) {
        guard workspace.resolvedPane == .content,
              let connection = workspace.connection,
              workspace.sessionState != nil else {
            navigationSidebar.objectBrowser.updateSidebarState(nil)
            return
        }
        navigationSidebar.objectBrowser.updateSidebarState(SharedSidebarState.forConnection(connection.id))
    }

    var commandActions: MainContentCommandActions? {
        sessionState?.coordinator.commandActions
    }

    // Any hosted connection's actions can ask, since the question covers every connection in the window.
    var closeQuestionActions: MainContentCommandActions? {
        commandActions ?? workspaces.workspaces.lazy.compactMap { $0.sessionState?.coordinator.commandActions }.first
    }

    var currentPane: ConnectionWindowPane {
        workspaces.selected?.resolvedPane ?? .unavailable(.notConnected)
    }

    static func isConnected(phase: ConnectionWindowPhase, pane: ConnectionWindowPane) -> Bool {
        guard phase == .connected else { return false }
        return pane == .content
    }

    var isConnected: Bool {
        Self.isConnected(phase: phase, pane: currentPane)
    }

    private var paneConnection: DatabaseConnection? {
        workspaces.selected?.connection
    }

    @ViewBuilder
    private func buildSidebarView(for workspace: ConnectionWorkspace) -> some View {
        if workspace.resolvedPane == .content,
           let session = workspace.session,
           let sessionState = workspace.sessionState {
            SidebarView(
                sidebarState: SharedSidebarState.forConnection(session.connection.id),
                windowState: sessionState.coordinator.windowSidebarState,
                pendingTruncates: sessionBinding(for: workspace, get: { $0.pendingTruncates }, set: { $0.pendingTruncates = $1 }, defaultValue: []),
                pendingDeletes: sessionBinding(for: workspace, get: { $0.pendingDeletes }, set: { $0.pendingDeletes = $1 }, defaultValue: []),
                tableOperationOptions: sessionBinding(for: workspace, get: { $0.tableOperationOptions }, set: { $0.tableOperationOptions = $1 }, defaultValue: [:]),
                databaseType: session.connection.type,
                connectionId: session.connection.id,
                coordinator: sessionState.coordinator
            )
            .transaction { $0.animation = nil }
        } else {
            Color.clear
        }
    }

    @ViewBuilder
    private func buildDetailView(for workspace: ConnectionWorkspace) -> some View {
        let pane = workspace.resolvedPane
        // The pane's closures name the id: the workspace retains this tree, so capturing it is a cycle.
        let connectionId = workspace.connectionId
        if pane == .connecting, let pendingConnection = workspace.connection {
            ConnectingStateView(connection: pendingConnection) { [weak self] in
                self?.cancelConnectionAttempt(for: connectionId)
            }
        } else if case .unavailable(let reason) = pane, let connection = workspace.connection {
            ConnectionUnavailableView(
                connection: connection,
                reason: reason,
                canEditConnection: ConnectionRecoveryPerformer.canEdit(connection),
                activity: workspace.paneActivity,
                onPrimaryAction: { [weak self] in
                    self?.performUnavailablePrimaryAction(reason, for: connectionId)
                },
                onRetry: { [weak self] in self?.reconnectWorkspace(connectionId) },
                onShowConnections: { [weak self] in self?.openConnectionList() },
                shell: workspace.serverShell,
                onOpenSSHShell: Self.canOpenServerShell(for: reason, on: connection)
                    ? { [weak self] in self?.openServerShell(for: connectionId) }
                    : nil
            )
        } else if pane == .content,
                  let session = workspace.session,
                  let trailingPaneState = workspace.trailingPaneState,
                  let sessionState = workspace.sessionState {
            // The reconnect notice sits in the column's top accessory, so the content keeps its identity as it comes and goes.
            VStack(spacing: 0) {
                MainContentView(
                    connection: session.connection,
                    payload: workspace.payload,
                    windowTitle: windowTitleBinding(for: workspace),
                    windowSubtitle: windowSubtitleBinding(for: workspace),
                    windowRepresentedURL: windowRepresentedURLBinding(for: workspace),
                    pendingTruncates: sessionBinding(for: workspace, get: { $0.pendingTruncates }, set: { $0.pendingTruncates = $1 }, defaultValue: []),
                    pendingDeletes: sessionBinding(for: workspace, get: { $0.pendingDeletes }, set: { $0.pendingDeletes = $1 }, defaultValue: []),
                    tableOperationOptions: sessionBinding(for: workspace, get: { $0.tableOperationOptions }, set: { $0.tableOperationOptions = $1 }, defaultValue: [:]),
                    trailingPaneState: trailingPaneState,
                    tabManager: sessionState.tabManager,
                    toolbarState: sessionState.toolbarState,
                    coordinator: sessionState.coordinator
                )
            }
            .transaction { $0.animation = nil }
        } else {
            Color.clear
        }
    }

    @ViewBuilder
    private func buildInspectorView(for workspace: ConnectionWorkspace) -> some View {
        if workspace.resolvedPane == .content,
           let session = workspace.session,
           let paneState = workspace.trailingPaneState {
            RowInspectorView(
                paneState: paneState,
                connection: session.connection
            )
            .environment(\.commandActions, workspace.sessionState?.coordinator.commandActions)
        } else {
            TrailingPaneUnavailableView(
                surface: .inspector,
                reason: .forPane(workspace.resolvedPane),
                onConnect: connectAction(for: workspace)
            )
        }
    }

    @ViewBuilder
    private func buildAssistantView(for workspace: ConnectionWorkspace) -> some View {
        if workspace.resolvedPane == .content,
           let session = workspace.session,
           let paneState = workspace.trailingPaneState {
            AssistantPaneView(
                connection: session.connection,
                paneState: paneState
            )
            .environment(\.commandActions, workspace.sessionState?.coordinator.commandActions)
        } else {
            TrailingPaneUnavailableView(
                surface: .assistant,
                reason: .forPane(workspace.resolvedPane),
                onConnect: connectAction(for: workspace)
            )
        }
    }

    // The header of the pane beside it: the surface's own while its content is up, or the picker alone.
    @ViewBuilder
    private func buildTrailingHeader(_ surface: TrailingPaneSurface, for workspace: ConnectionWorkspace) -> some View {
        if workspace.resolvedPane == .content, workspace.session != nil, let paneState = workspace.trailingPaneState {
            switch surface {
            case .inspector: InspectorPaneHeader(paneState: paneState)
            case .assistant: AssistantPaneHeader(paneState: paneState)
            }
        } else {
            TrailingPaneHeaderView(surface: surface, paneState: workspace.trailingPaneState, hasContent: false) { _ in
                EmptyView()
            }
        }
    }

    private func refreshTrailingPanes(of workspace: ConnectionWorkspace) {
        workspace.panes.inspector.rootView = AnyView(buildInspectorView(for: workspace).onSplitItem())
        workspace.panes.assistant.rootView = AnyView(buildAssistantView(for: workspace).onSplitItem())
        workspace.panes.inspectorHeader.rootView = AnyView(buildTrailingHeader(.inspector, for: workspace).onSplitItem())
        workspace.panes.assistantHeader.rootView = AnyView(buildTrailingHeader(.assistant, for: workspace).onSplitItem())
    }

    func rebuildTrailingPanes() {
        guard let selected = workspaces.selected else { return }
        refreshTrailingPanes(of: selected)
    }

    // The window's own reconnect, offered only while the connection is down rather than dialing.
    private func connectAction(for workspace: ConnectionWorkspace) -> (() -> Void)? {
        guard workspace.resolvedPane != .connecting else { return nil }
        let connectionId = workspace.connectionId
        return { [weak self] in self?.reconnectWorkspace(connectionId) }
    }

    // MARK: - Session Bindings

    private func sessionBinding<T>(
        for workspace: ConnectionWorkspace,
        get: @escaping (ConnectionSession) -> T,
        set: @escaping (inout ConnectionSession, T) -> Void,
        defaultValue: T
    ) -> Binding<T> {
        let connectionId = workspace.connectionId
        return Binding(
            get: { [weak workspace] in
                guard let session = workspace?.session else { return defaultValue }
                return get(session)
            },
            set: { newValue in
                Task {
                    DatabaseManager.shared.updateSession(connectionId) { session in
                        set(&session, newValue)
                    }
                }
            }
        )
    }

    private func windowTitleBinding(for workspace: ConnectionWorkspace) -> Binding<String> {
        Binding(
            get: { [weak self] in self?.windowTitle ?? "" },
            set: { [weak self, weak workspace] newValue in
                guard let self, let workspace, self.isShowing(workspace) else { return }
                self.windowTitle = newValue
            }
        )
    }

    private func windowSubtitleBinding(for workspace: ConnectionWorkspace) -> Binding<String> {
        Binding(
            get: { [weak self] in self?.windowSubtitle ?? "" },
            set: { [weak self, weak workspace] newValue in
                guard let self, let workspace, self.isShowing(workspace) else { return }
                self.windowSubtitle = newValue
            }
        )
    }

    private func windowRepresentedURLBinding(for workspace: ConnectionWorkspace) -> Binding<URL?> {
        Binding(
            get: { [weak self] in self?.windowRepresentedURL },
            set: { [weak self, weak workspace] newValue in
                guard let self, let workspace, self.isShowing(workspace) else { return }
                self.windowRepresentedURL = newValue
            }
        )
    }

    private func isShowing(_ workspace: ConnectionWorkspace) -> Bool {
        workspaces.selectedConnectionId == workspace.connectionId
    }

    // MARK: - Trailing Pane

    private func reconcileTrailingSurfaceAvailability() {
        guard isViewLoaded else { return }
        // An open conversation holds a floor only while the Assistant is on.
        for workspace in workspaces.workspaces {
            AgentModeSafeModeFloor.reapply(for: workspace.connectionId)
        }
        showSelectedTrailingPane()
        toolbarOwner?.refreshContext()
        toolbarOwner?.managedToolbar.validateVisibleItems()
    }

    @objc override func toggleInspector(_ sender: Any?) {
        toggleInspector()
    }

    @objc func toggleAssistant(_ sender: Any?) {
        toggleAssistant()
    }

    // MARK: - Workspace Rail

    var hasSeveralWorkspaces: Bool {
        WorkspaceRailStore.entries.count > 1
    }

    var isWorkspaceRailVisible: Bool {
        navigationSidebar?.isRailVisible ?? false
    }


    func toggleWorkspaceRail() {
        AppSettingsManager.shared.general.showWorkspaceRail.toggle()
    }

    // Every window's strip lists every workspace, so the count is app-wide and moves without this window's phase
    // moving. Held so a pane change can re-decide the strip.
    private var hostedWorkspaceCount = 0

    func applyRailVisibility(workspaceCount: Int) {
        hostedWorkspaceCount = workspaceCount
        setWorkspaceRailVisible(
            ConnectionWindowPaneResolver.showsWorkspaceRail(
                preferenceEnabled: AppSettingsManager.shared.general.showWorkspaceRail,
                workspaceCount: workspaceCount,
                isClosing: phase == .closing
            )
        )
        applyChromeStandingOnRail()
    }

    private func setWorkspaceRailVisible(_ visible: Bool) {
        guard let navigationSidebar, navigationSidebar.isRailVisible != visible else { return }
        let animated = view.window != nil && !reducesMotion()
        navigationSidebar.setRailVisible(visible, animated: animated) { [weak self] in
            self?.recomputeWindowMinSize()
        }
    }

    func activateWorkspace(offsetBy offset: Int) {
        navigationSidebar?.railController.activateWorkspace(offsetBy: offset)
    }

    // MARK: - Sidebar

    var isSidebarCollapsed: Bool {
        sidebarSplitItem?.isCollapsed ?? true
    }

    var isSidebarUserCollapsible: Bool {
        sidebarSplitItem?.canCollapse ?? false
    }

    var sidebarThicknessRange: (min: CGFloat, max: CGFloat) {
        (sidebarSplitItem?.minimumThickness ?? 0, sidebarSplitItem?.maximumThickness ?? 0)
    }

    var railAllowance: CGFloat {
        navigationSidebar?.railAllowance ?? 0
    }

    func focusSidebarSearch() {
        expandSidebarIfCollapsed()
        navigationSidebar.objectBrowser.focusSearchField()
    }

    @discardableResult
    func focusSidebarObjectList() -> Bool {
        expandSidebarIfCollapsed()
        return navigationSidebar.objectBrowser.focusObjectList()
    }

    var canFocusObjectList: Bool {
        navigationSidebar.objectBrowser.hasObjectList
    }

    var focusedObjectTree: DatabaseTreeOutlineCoordinator? {
        navigationSidebar?.objectBrowser.focusedObjectTree
    }

    @discardableResult
    func focusConnectionsRail() -> Bool {
        guard canFocusConnections, let window = view.window else { return false }
        expandSidebarIfCollapsed()
        return window.makeFirstResponder(navigationSidebar.railController.keyboardTarget)
    }

    // Shown by the window's own rule; a strip that rule keeps hidden has nothing to focus.
    var canFocusConnections: Bool {
        navigationSidebar?.isRailVisible ?? false
    }

    @objc func createTableFolder(_ sender: Any?) {
        expandSidebarIfCollapsed()
        navigationSidebar.objectBrowser.createBrowsedTableFolder()
    }

    var canCreateTableFolder: Bool {
        navigationSidebar?.objectBrowser.canCreateBrowsedTableFolder ?? false
    }

    var shownSidebarPane: NSViewController? {
        navigationSidebar?.objectBrowser.shownPane
    }

    private func expandSidebarIfCollapsed() {
        guard sidebarSplitItem?.isCollapsed == true else { return }
        sidebarSplitItem?.animator().isCollapsed = false
    }

    func presentDatabaseFilter() {
        presentSidebarFilter(.databases)
    }

    func clearDatabaseFilter() {
        clearSidebarFilter(.databases)
    }

    func presentSchemaFilter() {
        guard let target = browsedSchemaFilterTarget else { return }
        presentSidebarFilter(target)
    }

    func clearSchemaFilter() {
        guard let target = browsedSchemaFilterTarget else { return }
        clearSidebarFilter(target)
    }

    private var browsedSchemaFilterTarget: SidebarFilterTarget? {
        guard let session = currentSession else { return nil }
        return .schemas(database: DatabaseManager.shared.browseDatabaseName(for: session.connection))
    }

    private func presentSidebarFilter(_ target: SidebarFilterTarget) {
        guard let connectionId = currentSession?.connection.id else { return }
        if sidebarSplitItem?.isCollapsed == true {
            sidebarSplitItem?.isCollapsed = false
        }
        navigationSidebar.objectBrowser.presentFilter(
            target,
            connectionId: connectionId,
            sidebarState: SharedSidebarState.forConnection(connectionId)
        )
    }

    private func clearSidebarFilter(_ target: SidebarFilterTarget) {
        guard let connectionId = currentSession?.connection.id else { return }
        let state = SharedSidebarState.forConnection(connectionId)
        guard !state.filterSelection(for: target).isEmpty else { return }
        state.setFilterSelection([], for: target)
    }

    // MARK: - Dynamic Window Minimum Size

    static let baseWindowMinWidth: CGFloat = 720
    static let baseWindowMinHeight: CGFloat = 480
    static let sidebarMinThickness = NavigationSidebarViewController.objectBrowserMinimumThickness
    static let defaultDetailMinThickness: CGFloat = 400
    static let inspectorMinThickness: CGFloat = 270
    private static let sidebarMaxThickness: CGFloat = 600

    static func resolveDetailMinimumThickness(for tabType: TabType?) -> CGFloat {
        guard let tabType else { return defaultDetailMinThickness }
        switch tabType {
        case .usersRoles:
            return UsersRolesLayoutMetrics.tabMinimumWidth
        case .tableHealth:
            return TableHealthLayoutMetrics.tabMinimumWidth
        case .query, .table, .createTable, .erDiagram, .serverDashboard, .insights, .objectSource,
             .versionHistory, .tableListing, .routineDebug, .liveMessages, .terminal:
            return defaultDetailMinThickness
        }
    }

    static func resolveSidebarMinimumThickness(railAllowance: CGFloat) -> CGFloat {
        sidebarMinThickness + railAllowance
    }

    static func resolveSidebarMaximumThickness(railAllowance: CGFloat) -> CGFloat {
        sidebarMaxThickness + railAllowance
    }

    static func resolveWindowMinWidth(
        detailMinimum: CGFloat,
        sidebarVisible: Bool,
        inspectorVisible: Bool,
        sidebarMinimum: CGFloat,
        dividerThickness: CGFloat
    ) -> CGFloat {
        var width = detailMinimum
        if sidebarVisible {
            width += sidebarMinimum + dividerThickness
        }
        if inspectorVisible {
            width += inspectorMinThickness + dividerThickness
        }
        return max(baseWindowMinWidth, width)
    }

    func updateDetailMinimumThickness(for tabType: TabType?, connectionId: UUID) {
        guard workspaces.selectedConnectionId == connectionId else { return }
        let resolved = Self.resolveDetailMinimumThickness(for: tabType)
        guard let detailSplitItem, detailSplitItem.minimumThickness != resolved else { return }
        detailSplitItem.minimumThickness = resolved
        recomputeWindowMinSize()
    }

    func applyDetailMinimumThicknessForSelection() {
        guard let selected = workspaces.selected else { return }
        updateDetailMinimumThickness(
            for: selected.sessionState?.tabManager.selectedTab?.tabType,
            connectionId: selected.connectionId
        )
    }

    private func applySidebarThicknessRange() {
        guard let sidebarSplitItem else { return }
        let railAllowance = navigationSidebar?.railAllowance ?? 0
        let minimum = Self.resolveSidebarMinimumThickness(railAllowance: railAllowance)
        let maximum = Self.resolveSidebarMaximumThickness(railAllowance: railAllowance)
        if sidebarSplitItem.minimumThickness != minimum {
            sidebarSplitItem.minimumThickness = minimum
        }
        if sidebarSplitItem.maximumThickness != maximum {
            sidebarSplitItem.maximumThickness = maximum
        }
    }

    func recomputeWindowMinSize() {
        applySidebarThicknessRange()
        guard let window = view.window else { return }
        let sidebarVisible = !(sidebarSplitItem?.isCollapsed ?? true)
        let inspectorVisible = !(inspectorSplitItem?.isCollapsed ?? true)

        let resolvedWidth = Self.resolveWindowMinWidth(
            detailMinimum: detailSplitItem?.minimumThickness ?? Self.defaultDetailMinThickness,
            sidebarVisible: sidebarVisible,
            inspectorVisible: inspectorVisible,
            sidebarMinimum: sidebarSplitItem?.minimumThickness ?? Self.sidebarMinThickness,
            dividerThickness: splitView.dividerThickness
        )
        let newMinSize = NSSize(width: resolvedWidth, height: Self.baseWindowMinHeight)

        guard window.minSize != newMinSize else { return }
        window.minSize = newMinSize

        var frame = window.frame
        var resized = false
        if frame.size.width < resolvedWidth {
            frame.size.width = resolvedWidth
            resized = true
        }
        if frame.size.height < Self.baseWindowMinHeight {
            frame.size.height = Self.baseWindowMinHeight
            resized = true
        }
        if resized {
            window.setFrame(frame, display: true, animate: false)
        }
    }

    // MARK: - Pane Chrome

    func applyPaneChrome() {
        applyRailVisibility(workspaceCount: hostedWorkspaceCount)
    }

    private func applyChromeStandingOnRail() {
        applyTabStripVisibility()
        toolbarOwner?.managedToolbar.validateVisibleItems()
        recomputeWindowMinSize()
    }

    override func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        if item.action == #selector(toggleInspector(_:)) {
            return canToggleTrailingPane
        }
        return super.validateUserInterfaceItem(item)
    }
}

// MARK: - Inspector Environment

internal extension EnvironmentValues {
    @Entry var commandActions: MainContentCommandActions?
}
