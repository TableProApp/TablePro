import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
private final class RecordingToolbar: NSToolbar {
    typealias PendingSnapshot = (hasPendingChanges: Bool, hasDataPendingChanges: Bool)

    private(set) var validationCount = 0
    private(set) var pendingSnapshots: [PendingSnapshot] = []
    var pendingSnapshotProvider: (() -> PendingSnapshot)?

    override func validateVisibleItems() {
        validationCount += 1
        if let snapshot = pendingSnapshotProvider?() {
            pendingSnapshots.append(snapshot)
        }
    }
}

@MainActor
struct MainWindowToolbarValidationTests {
    private let sessionScopedIdentifiers: [NSToolbarItem.Identifier] = [
        MainWindowToolbar.refresh,
        MainWindowToolbar.quickSwitcher,
        MainWindowToolbar.newTab,
        MainWindowToolbar.exportTables,
        MainWindowToolbar.saveChanges,
        MainWindowToolbar.previewSQL,
        MainWindowToolbar.importTables,
        MainWindowToolbar.results,
    ]

    private func makeContext(
        connected: Bool = true,
        tabKind: TabType? = .query,
        pendingChange: PendingChangeKind? = nil,
        hasDataPendingChanges: Bool = false,
        blocksAllWrites: Bool = false,
        supportsImport: Bool = true
    ) -> ToolbarContext {
        ToolbarContext(
            tabKind: tabKind,
            isConnected: connected,
            hasSelectedWorkspace: true,
            pendingChange: pendingChange,
            hasDataPendingChanges: hasDataPendingChanges,
            blocksAllWrites: blocksAllWrites,
            supportsImport: supportsImport
        )
    }

    private func isEnabled(_ identifier: NSToolbarItem.Identifier, _ context: ToolbarContext) -> Bool {
        ToolbarContextResolver.isEnabled(identifier, context: context)
    }

    private func makeRecordingOwner() -> (owner: MainWindowToolbar, toolbar: RecordingToolbar) {
        let identifier = NSToolbar.Identifier("com.TablePro.tests.toolbar.\(UUID().uuidString)")
        let toolbar = RecordingToolbar(identifier: identifier)
        let owner = MainWindowToolbar(managedToolbar: toolbar)
        toolbar.autosavesConfiguration = false
        return (owner, toolbar)
    }

    private func runLoopTurn() async {
        await withCheckedContinuation { continuation in
            RunLoop.main.perform { continuation.resume() }
        }
    }

    @Test("Save Changes disabled when safe mode blocks writes")
    func saveChangesBlockedBySafeMode() {
        let context = makeContext(pendingChange: .data, blocksAllWrites: true)
        #expect(isEnabled(MainWindowToolbar.saveChanges, context) == false)
    }

    @Test("Save Changes disabled when no pending changes")
    func saveChangesDisabledWhenNoPending() {
        #expect(isEnabled(MainWindowToolbar.saveChanges, makeContext()) == false)
    }

    @Test("Save Changes enabled when pending changes, connected, writes allowed")
    func saveChangesEnabledHappyPath() {
        #expect(isEnabled(MainWindowToolbar.saveChanges, makeContext(pendingChange: .data)))
    }

    @Test("Save Changes answers for every kind of staged change", arguments: [
        PendingChangeKind.data, .structure, .createTable, .principals, .file,
    ])
    func saveChangesAnswersForEveryKind(kind: PendingChangeKind) {
        #expect(isEnabled(MainWindowToolbar.saveChanges, makeContext(pendingChange: kind)))
    }

    @Test("Save Changes disabled when disconnected")
    func saveChangesDisabledWhenDisconnected() {
        let context = makeContext(connected: false, pendingChange: .data)
        #expect(isEnabled(MainWindowToolbar.saveChanges, context) == false)
    }

    @Test("Results answers on a query tab and nowhere else", arguments: [
        TabType.query, .table, .createTable, .erDiagram, .serverDashboard, .usersRoles, .insights, .objectSource,
    ])
    func resultsIsPerTabKind(tabKind: TabType) {
        #expect(isEnabled(MainWindowToolbar.results, makeContext(tabKind: tabKind)) == (tabKind == .query))
    }

    @Test("Import disabled when safe mode blocks writes")
    func importBlockedBySafeMode() {
        #expect(isEnabled(MainWindowToolbar.importTables, makeContext(blocksAllWrites: true)) == false)
    }

    @Test("Import requires plugin support")
    func importRequiresPluginSupport() {
        #expect(isEnabled(MainWindowToolbar.importTables, makeContext(supportsImport: false)) == false)
    }

    @Test("Export requires only connection")
    func exportRequiresConnection() {
        #expect(isEnabled(MainWindowToolbar.exportTables, makeContext(connected: true)))
        #expect(isEnabled(MainWindowToolbar.exportTables, makeContext(connected: false)) == false)
    }

    @Test("Preview SQL requires data pending changes and connection")
    func previewSQLRequirements() {
        let neither = makeContext(connected: false, hasDataPendingChanges: false)
        let onlyConnected = makeContext(connected: true, hasDataPendingChanges: false)
        let onlyPending = makeContext(connected: false, hasDataPendingChanges: true)
        let both = makeContext(connected: true, hasDataPendingChanges: true)
        #expect(isEnabled(MainWindowToolbar.previewSQL, neither) == false)
        #expect(isEnabled(MainWindowToolbar.previewSQL, onlyConnected) == false)
        #expect(isEnabled(MainWindowToolbar.previewSQL, onlyPending) == false)
        #expect(isEnabled(MainWindowToolbar.previewSQL, both))
    }

    @Test("A dirty query file lights Save and leaves Preview SQL dim")
    func dirtyFileIsNotPreviewable() {
        let context = makeContext(pendingChange: .file, hasDataPendingChanges: false)
        #expect(isEnabled(MainWindowToolbar.saveChanges, context))
        #expect(isEnabled(MainWindowToolbar.previewSQL, context) == false)
    }

    // The activity area reports a failed connection and offers its Safe Mode menu, so it answers with no session.
    @Test("The activity area answers without a session, and Refresh does not")
    func activityNeedsNoSession() {
        let disconnected = makeContext(connected: false)
        #expect(isEnabled(MainWindowToolbar.activity, disconnected))
        #expect(isEnabled(MainWindowToolbar.refresh, disconnected) == false)
        #expect(isEnabled(MainWindowToolbar.refresh, makeContext()))
    }

    @Test("The activity area needs a selected workspace, not a session")
    func activityNeedsAWorkspace() {
        #expect(isEnabled(MainWindowToolbar.activity, ToolbarContext(hasSelectedWorkspace: true)))
        #expect(!isEnabled(MainWindowToolbar.activity, ToolbarContext()))
    }

    // No subject disables every item rather than leaving a live-looking button that does nothing.
    @Test("Every toolbar item needs something behind it")
    func otherItemsNeedASubject() {
        let owner = MainWindowToolbar()
        // Support TablePro answers to the account, not a connection.
        let connectionScoped = MainWindowToolbar.allowedItemIdentifiers.filter {
            !$0.rawValue.hasPrefix("NSToolbar") && $0 != MainWindowToolbar.supportTablePro
        }
        for identifier in connectionScoped + [MainWindowToolbar.navigateBack, MainWindowToolbar.navigateForward] {
            #expect(
                !owner.validateToolbarItem(NSToolbarItem(itemIdentifier: identifier)),
                "\(identifier.rawValue) answered with no connection behind it"
            )
        }
    }

    @Test("An unknown identifier does not answer")
    func unknownIdentifierIsDisabled() {
        let unknown = NSToolbarItem.Identifier("com.test.unknown")
        #expect(isEnabled(unknown, makeContext()) == false)
        #expect(isEnabled(unknown, makeContext(connected: false)) == false)
    }

    @Test("The inspector toggle answers whether the pane can be toggled, not whether a session is up")
    func inspectorFollowsTheTrailingPane() {
        let closable = ToolbarContext(
            isConnected: false,
            hasSelectedWorkspace: true,
            canToggleTrailingPane: true
        )
        let stranded = ToolbarContext(
            isConnected: true,
            hasSelectedWorkspace: true,
            canToggleTrailingPane: false
        )
        #expect(isEnabled(MainWindowToolbar.inspector, closable))
        #expect(isEnabled(MainWindowToolbar.inspector, stranded) == false)
    }

    @Test("A session that is up or reconnecting counts as live")
    func connectedAndReconnectingCountAsLiveSession() {
        #expect(MainWindowToolbar.hasLiveSession(.connected) == true)
        #expect(MainWindowToolbar.hasLiveSession(.connecting) == true)
        #expect(MainWindowToolbar.hasLiveSession(.disconnected) == false)
        #expect(MainWindowToolbar.hasLiveSession(.error("boom")) == false)
    }

    @Test("A running query does not change what the connection state says")
    func runningQueryDoesNotChangeConnectionState() {
        let state = ConnectionToolbarState()
        state.updateConnectionState(from: .connected)
        #expect(state.connectionState == .connected)

        state.updateConnectionState(from: .connecting)
        #expect(state.connectionState == .connecting)

        state.updateConnectionState(from: .disconnected)
        #expect(MainWindowToolbar.hasLiveSession(state.connectionState) == false)
    }

    @Test("A connection error keeps its message through the mapping")
    func connectionErrorKeepsItsMessage() {
        #expect(ToolbarConnectionState(status: .error("boom")) == .error("boom"))
        #expect(ToolbarConnectionState(status: .connecting) == .connecting)
        #expect(ToolbarConnectionState(status: .connected) == .connected)
        #expect(ToolbarConnectionState(status: .disconnected) == .disconnected)
    }

    @Test("Session-scoped items stay enabled while a query runs")
    func sessionScopedItemsStayEnabledWhileExecuting() {
        let context = makeContext(
            connected: MainWindowToolbar.hasLiveSession(.connected),
            pendingChange: .data,
            hasDataPendingChanges: true
        )
        for identifier in sessionScopedIdentifiers {
            #expect(isEnabled(identifier, context), "\(identifier.rawValue)")
        }
    }

    @Test("Session-scoped items stay disabled when the session is gone")
    func sessionScopedItemsDisabledWhenNotLive() {
        for state: ToolbarConnectionState in [.disconnected, .error("boom")] {
            let context = makeContext(
                connected: MainWindowToolbar.hasLiveSession(state),
                pendingChange: .data,
                hasDataPendingChanges: true
            )
            for identifier in sessionScopedIdentifiers {
                #expect(isEnabled(identifier, context) == false, "\(identifier.rawValue)")
            }
        }
    }

    @Test("Item validation reads the live session, not the connected state alone")
    func validateToolbarItemFollowsLiveSession() {
        let coordinatorFixture = makeFixture()
        let coordinator = coordinatorFixture.coordinator
        let owner = MainWindowToolbar()
        owner.repoint(to: coordinator)
        let refresh = NSToolbarItem(itemIdentifier: MainWindowToolbar.refresh)

        coordinator.toolbarState.connectionState = .connected
        #expect(owner.validateToolbarItem(refresh) == true)

        _ = coordinator.tabExecution.claim(UUID())
        #expect(coordinator.toolbarState.connectionState == .connected)
        #expect(owner.validateToolbarItem(refresh) == true)

        coordinator.toolbarState.connectionState = .disconnected
        #expect(owner.validateToolbarItem(refresh) == false)
    }

    @Test("Pending changes revalidate native items with the final state")
    func pendingChangesRevalidateNativeItems() async throws {
        let coordinatorFixture = makeFixture()
        let coordinator = coordinatorFixture.coordinator
        let (owner, toolbar) = makeRecordingOwner()
        defer { owner.invalidate() }
        coordinator.toolbarState.connectionState = .connected
        toolbar.pendingSnapshotProvider = {
            (
                coordinator.toolbarState.hasPendingChanges,
                coordinator.toolbarState.hasDataPendingChanges
            )
        }
        owner.repoint(to: coordinator)

        let dirtyBaseline = toolbar.validationCount
        coordinator.toolbarState.hasDataPendingChanges = true
        coordinator.toolbarState.hasPendingChanges = true
        try await waitUntil { toolbar.validationCount > dirtyBaseline }

        #expect(toolbar.validationCount > dirtyBaseline)
        let dirtySnapshot = try #require(toolbar.pendingSnapshots.last)
        #expect(dirtySnapshot.hasPendingChanges == true)
        #expect(dirtySnapshot.hasDataPendingChanges == true)

        let cleanBaseline = toolbar.validationCount
        coordinator.toolbarState.hasDataPendingChanges = false
        coordinator.toolbarState.hasPendingChanges = false
        try await waitUntil { toolbar.validationCount > cleanBaseline }

        #expect(toolbar.validationCount > cleanBaseline)
        let cleanSnapshot = try #require(toolbar.pendingSnapshots.last)
        #expect(cleanSnapshot.hasPendingChanges == false)
        #expect(cleanSnapshot.hasDataPendingChanges == false)
    }

    // Add Row waits for the schema, which a table load fetches after its rows, with no event to revalidate on.
    @Test("Each schema landing on the selected tab revalidates the items")
    func schemaArrivalRevalidates() async throws {
        let coordinatorFixture = makeFixture()
        let (owner, toolbar) = makeRecordingOwner()
        defer { owner.invalidate() }
        coordinatorFixture.tabManager.addTab()
        owner.repoint(to: coordinatorFixture.coordinator)
        let index = try #require(coordinatorFixture.tabManager.selectedTabIndex)

        for _ in 0 ..< 2 {
            let baseline = toolbar.validationCount
            coordinatorFixture.tabManager.mutate(at: index) { $0.metadataVersion += 1 }
            try await waitUntil { toolbar.validationCount > baseline }
        }
    }

    @Test("Overflow Save and Preview use the pending-change predicates")
    func overflowPendingActionsValidateAgainstCurrentState() throws {
        let coordinatorFixture = makeFixture()
        let coordinator = coordinatorFixture.coordinator
        let owner = MainWindowToolbar()
        defer { owner.invalidate() }
        coordinator.toolbarState.connectionState = .connected
        owner.repoint(to: coordinator)

        let saveItem = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.saveChanges,
                willBeInsertedIntoToolbar: true
            )
        )
        let saveMenuItem = try #require(saveItem.menuFormRepresentation)
        let previewItem = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.previewSQL,
                willBeInsertedIntoToolbar: true
            )
        )
        let previewMenuItem = try #require(previewItem.menuFormRepresentation)

        coordinator.toolbarState.pendingChange = .data
        coordinator.toolbarState.hasDataPendingChanges = true
        #expect(owner.validateMenuItem(saveMenuItem) == true)
        #expect(owner.validateMenuItem(previewMenuItem) == true)

        coordinator.toolbarState.pendingChange = nil
        coordinator.toolbarState.hasDataPendingChanges = false
        #expect(owner.validateMenuItem(saveMenuItem) == false)
        #expect(owner.validateMenuItem(previewMenuItem) == false)
    }

    @Test("A queued validation cannot cross a toolbar repoint")
    func queuedValidationCannotCrossRepoint() async throws {
        let firstFixture = makeFixture()
        let secondFixture = makeFixture()
        let first = firstFixture.coordinator
        let second = secondFixture.coordinator
        let (owner, toolbar) = makeRecordingOwner()
        defer { owner.invalidate() }

        owner.repoint(to: first)
        first.toolbarState.hasPendingChanges = true
        owner.repoint(to: second)
        let repointBaseline = toolbar.validationCount
        await runLoopTurn()
        #expect(toolbar.validationCount == repointBaseline)

        first.toolbarState.hasPendingChanges = false
        await runLoopTurn()
        #expect(toolbar.validationCount == repointBaseline)

        second.toolbarState.hasPendingChanges = true
        try await waitUntil { toolbar.validationCount > repointBaseline }
        #expect(toolbar.validationCount > repointBaseline)
    }

    @Test("Invalidation drops queued and future pending-state callbacks")
    func invalidationDropsPendingStateCallbacks() async {
        let coordinatorFixture = makeFixture()
        let coordinator = coordinatorFixture.coordinator
        let (owner, toolbar) = makeRecordingOwner()

        owner.repoint(to: coordinator)
        coordinator.toolbarState.hasPendingChanges = true
        owner.invalidate()
        let invalidationBaseline = toolbar.validationCount
        await runLoopTurn()
        #expect(toolbar.validationCount == invalidationBaseline)

        coordinator.toolbarState.hasPendingChanges = false
        await runLoopTurn()
        #expect(toolbar.validationCount == invalidationBaseline)
    }

    // AppKit files the arrangement in the real standard domain, which the unit host and the sandbox must not touch.
    @Test("Toolbar is configured for user customization, and autosaves only outside the test host and sandbox")
    func toolbarConfigurationAutosavesOnlyInProduction() {
        let coordinatorFixture = makeFixture()
        let coordinator = coordinatorFixture.coordinator
        let owner = MainWindowToolbar()
        owner.repoint(to: coordinator)
        #expect(owner.managedToolbar.identifier == MainWindowToolbar.toolbarIdentifier)
        #expect(owner.managedToolbar.allowsUserCustomization == true)
        #expect(!SplitViewAutosaveName.allowsAutosave)
        #expect(owner.managedToolbar.autosavesConfiguration == false)
    }

    @Test("Allowed item identifiers are a superset of defaults so restored items survive autosave")
    func allowedItemIdentifiersAreSupersetOfDefaults() {
        let coordinatorFixture = makeFixture()
        let coordinator = coordinatorFixture.coordinator
        let owner = MainWindowToolbar()
        owner.repoint(to: coordinator)
        let toolbar = owner.managedToolbar
        let defaults = Set(owner.toolbarDefaultItemIdentifiers(toolbar))
        let allowed = Set(owner.toolbarAllowedItemIdentifiers(toolbar))
        #expect(defaults.isSubset(of: allowed))
    }

    private func makeFixture() -> CoordinatorFixture {
        CoordinatorFixture(connection: TestFixtures.makeConnection(database: "db_a"))
    }
}

@MainActor
struct MainWindowToolbarRepointTests {
    private func makeFixture() -> CoordinatorFixture {
        CoordinatorFixture(connection: TestFixtures.makeConnection(database: "db_a"))
    }

    @Test("Repointing changes the subject the items read")
    func repointChangesTheSubject() {
        let firstFixture = makeFixture()
        let secondFixture = makeFixture()
        let first = firstFixture.coordinator
        let second = secondFixture.coordinator
        let owner = MainWindowToolbar()

        owner.repoint(to: first)
        #expect(owner.coordinator === first)

        owner.repoint(to: second)
        #expect(owner.coordinator === second)

        owner.repoint(to: nil)
        #expect(owner.coordinator == nil)
    }

    @Test("Repointing to the same coordinator is a no-op")
    func repointToSameCoordinatorIsIgnored() {
        let coordinatorFixture = makeFixture()
        let coordinator = coordinatorFixture.coordinator
        let owner = MainWindowToolbar()

        owner.repoint(to: coordinator)
        owner.repoint(to: coordinator)
        #expect(owner.coordinator === coordinator)
    }

    @Test("The Results glyph follows the repointed connection")
    func resultsSymbolFollowsTheRepointedConnection() throws {
        let collapsedFixture = makeFixture()
        let expandedFixture = makeFixture()
        let collapsed = collapsedFixture.coordinator
        let expanded = expandedFixture.coordinator
        collapsed.toolbarState.isResultsCollapsed = true
        expanded.toolbarState.isResultsCollapsed = false

        let owner = MainWindowToolbar()
        owner.repoint(to: collapsed)
        let item = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.results,
                willBeInsertedIntoToolbar: true
            ) as? StatefulToolbarItem
        )
        let provider = try #require(item.symbolProvider)
        #expect(provider() == "rectangle.bottomhalf.inset.filled")

        owner.repoint(to: expanded)
        #expect(provider() == "rectangle.inset.filled")

        owner.repoint(to: nil)
        #expect(provider() == "rectangle.bottomhalf.inset.filled")
    }

    @Test("The delegate builds every advertised item with no subject")
    func delegateNeverAnswersNil() {
        let owner = MainWindowToolbar()
        let buildable = MainWindowToolbar.allowedItemIdentifiers.filter { !$0.rawValue.hasPrefix("NSToolbar") }

        for identifier in buildable {
            let item = owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: identifier,
                willBeInsertedIntoToolbar: true
            )
            #expect(item != nil, "\(identifier.rawValue) must still build with no connection")
        }
    }
}

@MainActor
struct MainWindowToolbarNavigationValidationTests {
    private func context(
        connected: Bool = true,
        canNavigateBack: Bool = false,
        canNavigateForward: Bool = false
    ) -> ToolbarContext {
        ToolbarContext(
            tabKind: .table,
            isConnected: connected,
            hasSelectedWorkspace: true,
            canNavigateBack: canNavigateBack,
            canNavigateForward: canNavigateForward
        )
    }

    @Test("Back is disabled with an empty history rather than hidden")
    func backDisabledWithoutHistory() {
        #expect(ToolbarContextResolver.isEnabled(MainWindowToolbar.navigateBack, context: context()) == false)
    }

    @Test("Back is enabled once the tab has somewhere to go back to")
    func backEnabledWithHistory() {
        #expect(
            ToolbarContextResolver.isEnabled(
                MainWindowToolbar.navigateBack,
                context: context(canNavigateBack: true)
            )
        )
    }

    @Test("Back and Forward run out independently")
    func backAndForwardAreSeparate() {
        let onlyBack = context(canNavigateBack: true)
        #expect(ToolbarContextResolver.isEnabled(MainWindowToolbar.navigateBack, context: onlyBack))
        #expect(ToolbarContextResolver.isEnabled(MainWindowToolbar.navigateForward, context: onlyBack) == false)
    }

    @Test("Neither is offered without a connection")
    func bothNeedAConnection() {
        let disconnected = context(connected: false, canNavigateBack: true, canNavigateForward: true)
        #expect(ToolbarContextResolver.isEnabled(MainWindowToolbar.navigateBack, context: disconnected) == false)
        #expect(ToolbarContextResolver.isEnabled(MainWindowToolbar.navigateForward, context: disconnected) == false)
    }

    // Leading, after the sidebar toggle, as Finder and Safari place it. It dims with no history and never hides.
    @Test("The group leads the default set after the sidebar")
    func groupLeadsTheDefaultSet() {
        let defaults = MainWindowToolbar.defaultItemIdentifiers
        let sidebar = defaults.firstIndex(of: .sidebarTrackingSeparator)
        #expect(defaults.firstIndex(of: MainWindowToolbar.backForwardGroup) == sidebar.map { $0 + 1 })
        for tabKind: TabType? in [nil, .query, .table, .createTable, .serverDashboard] {
            let key = ToolbarContext(tabKind: tabKind).visibilityKey
            #expect(!ToolbarContextResolver.visibility(for: key).hides(MainWindowToolbar.backForwardGroup))
        }
    }
}

@MainActor
struct MainWindowToolbarAddRowValidationTests {
    private func context(
        connected: Bool, canAddRow: Bool, canRestorePreviousValues: Bool = false
    ) -> ToolbarContext {
        ToolbarContext(
            tabKind: .table,
            resultsMode: .data,
            isConnected: connected,
            hasSelectedWorkspace: true,
            canAddRow: canAddRow,
            canRestorePreviousValues: canRestorePreviousValues
        )
    }

    @Test("Add Row needs a live session and a tab that can take a row")
    func addRowEnablement() {
        #expect(ToolbarContextResolver.isEnabled(
            MainWindowToolbar.addRow,
            context: context(connected: true, canAddRow: true)
        ))
        #expect(!ToolbarContextResolver.isEnabled(
            MainWindowToolbar.addRow,
            context: context(connected: true, canAddRow: false)
        ))
        #expect(!ToolbarContextResolver.isEnabled(
            MainWindowToolbar.addRow,
            context: context(connected: false, canAddRow: true)
        ))
    }

    // An editable query result can take a row from the Data menu; the toolbar item belongs to table tabs.
    @Test("Add Row stays dim on a query tab whose result takes rows")
    func addRowDimsOnAQueryTab() {
        let context = ToolbarContext(
            tabKind: .query, resultsMode: .data, isConnected: true, hasSelectedWorkspace: true, canAddRow: true
        )
        #expect(!ToolbarContextResolver.isEnabled(MainWindowToolbar.addRow, context: context))
    }

    @Test("Restore Previous Values follows the tab, not the licence")
    func restorePreviousValuesValidation() {
        #expect(ToolbarContextResolver.isEnabled(
            MainWindowToolbar.restorePreviousValues,
            context: context(connected: true, canAddRow: false, canRestorePreviousValues: true)
        ))
        #expect(!ToolbarContextResolver.isEnabled(
            MainWindowToolbar.restorePreviousValues,
            context: context(connected: true, canAddRow: true, canRestorePreviousValues: false)
        ))
        #expect(!ToolbarContextResolver.isEnabled(
            MainWindowToolbar.restorePreviousValues,
            context: context(connected: false, canAddRow: true, canRestorePreviousValues: true)
        ))
    }
}
