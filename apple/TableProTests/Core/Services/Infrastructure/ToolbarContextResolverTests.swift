//
//  ToolbarContextResolverTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

struct ToolbarContextResolverTests {
    // `TabType` is not `CaseIterable`; a new kind fails the exhaustive switches in the resolver first.
    private static let tabKinds: [TabType] = [
        .query, .table, .createTable, .erDiagram, .serverDashboard, .usersRoles, .insights, .tableHealth,
        .objectSource, .versionHistory, .tableListing, .routineDebug, .liveMessages, .terminal,
    ]

    // The default items that take a click. Spaces and tracking separators are not counted.
    private static let defaultItems: [NSToolbarItem.Identifier] = [
        .toggleSidebar,
        MainWindowToolbar.backForwardGroup,
        MainWindowToolbar.activity,
        MainWindowToolbar.supportTablePro,
        MainWindowToolbar.newTab,
        MainWindowToolbar.filter,
        MainWindowToolbar.addRow,
        MainWindowToolbar.viewSwitcher,
        MainWindowToolbar.saveChanges,
        MainWindowToolbar.stop,
        MainWindowToolbar.run,
        MainWindowToolbar.inspector,
    ]

    private static func context(
        tabKind: TabType? = .table,
        resultsMode: ResultsViewMode? = .data,
        isConnected: Bool = true,
        pendingChange: PendingChangeKind? = nil,
        hasQueryText: Bool = false,
        isQueryExecuting: Bool = false,
        isQueryStoppable: Bool = false,
        acceptsNewRows: Bool = false
    ) -> ToolbarContext {
        ToolbarContext(
            tabKind: tabKind,
            resultsMode: resultsMode,
            isConnected: isConnected,
            hasSelectedWorkspace: true,
            canToggleTrailingPane: isConnected,
            pendingChange: pendingChange,
            hasQueryText: hasQueryText,
            isQueryExecuting: isQueryExecuting,
            isQueryStoppable: isQueryStoppable,
            acceptsNewRows: acceptsNewRows
        )
    }

    private static func hidden(_ context: ToolbarContext) -> Set<NSToolbarItem.Identifier> {
        ToolbarContextResolver.visibility(for: context.visibilityKey).hidden
    }

    private static var everyContext: [ToolbarContext] {
        var contexts: [ToolbarContext] = []
        for tabKind in tabKinds + [nil] {
            for isConnected in [true, false] {
                contexts.append(context(tabKind: tabKind, isConnected: isConnected))
            }
        }
        return contexts
    }

    // Support TablePro is left out: who has paid decides it, not the tab.
    private static func visibleCount(_ context: ToolbarContext) -> Int {
        let hiddenSet = hidden(context)
        return defaultItems.filter { $0 != MainWindowToolbar.supportTablePro && !hiddenSet.contains($0) }.count
    }

    private static func enabled(_ identifier: NSToolbarItem.Identifier, _ context: ToolbarContext) -> Bool {
        ToolbarContextResolver.isEnabled(identifier, context: context)
    }

    // MARK: - The item set

    // Sidebar, Back and Forward, the activity area, Support TablePro, New Tab, Filter, Add Row, the view switcher, Save,
    // Stop, Run and the inspector.
    @Test("The default set is the IA's, in order, with no Actions pull-down")
    func defaultSetIsTheIAs() {
        var unclickable: Set<NSToolbarItem.Identifier> = [.flexibleSpace, .space, .sidebarTrackingSeparator]
        if #available(macOS 14.0, *) {
            unclickable.insert(.inspectorTrackingSeparator)
        }
        let clickable = MainWindowToolbar.defaultItemIdentifiers.filter { !unclickable.contains($0) }
        #expect(clickable == Self.defaultItems)
    }

    @Test("No tab hides Support TablePro")
    func supportItemIgnoresTheTab() {
        for context in Self.everyContext {
            #expect(!Self.hidden(context).contains(MainWindowToolbar.supportTablePro))
        }
    }

    @Test("A query tab shows the whole set but Filter and Add Row, and Save only with something to save")
    func queryTabShowsEverything() {
        #expect(Self.visibleCount(Self.context(tabKind: .query)) == 8)
        #expect(Self.visibleCount(Self.context(tabKind: .query, pendingChange: .file)) == 9)
        #expect(Self.hidden(Self.context(tabKind: .query)).contains(MainWindowToolbar.filter))
        #expect(Self.hidden(Self.context(tabKind: .query, acceptsNewRows: true)).contains(MainWindowToolbar.addRow))
    }

    @Test("A table tab has Filter and no Run and Stop, Add Row when it takes rows, and Save only with something to save")
    func tableTabShowsItsSet() {
        #expect(Self.visibleCount(Self.context(tabKind: .table)) == 7)
        #expect(Self.visibleCount(Self.context(tabKind: .table, acceptsNewRows: true)) == 8)
        #expect(Self.visibleCount(Self.context(tabKind: .table, pendingChange: .data, acceptsNewRows: true)) == 9)
        #expect(!Self.hidden(Self.context(tabKind: .table)).contains(MainWindowToolbar.filter))
    }

    @Test("Add Row stands on a table tab that takes new rows and nowhere else", arguments: tabKinds + [nil])
    func addRowFollowsTheEditableTable(tabKind: TabType?) {
        for accepts in [true, false] {
            let hidden = Self.hidden(Self.context(tabKind: tabKind, acceptsNewRows: accepts))
            #expect(hidden.contains(MainWindowToolbar.addRow) == !(tabKind == .table && accepts))
        }
    }

    // The tab bar shows only from a second tab, so with none or one this is the one control on screen that opens a tab.
    @Test("New Tab stands with no tab, one tab, and every kind of tab")
    func newTabIsAlwaysOnScreen() {
        for context in Self.everyContext {
            #expect(!Self.hidden(context).contains(MainWindowToolbar.newTab))
        }
        #expect(Self.enabled(MainWindowToolbar.newTab, Self.context(tabKind: nil)))
        #expect(!Self.enabled(MainWindowToolbar.newTab, Self.context(tabKind: nil, isConnected: false)))
    }

    // A load, a save or a switch to Structure only dims it, so the toolbar never moves under the pointer.
    @Test("Add Row dims for what comes and goes and keeps its place")
    func addRowDimsForTransientState() {
        let ready = ToolbarContext(
            tabKind: .table, resultsMode: .data, isConnected: true, hasSelectedWorkspace: true, canAddRow: true,
            acceptsNewRows: true
        )
        let busy = ToolbarContext(
            tabKind: .table, resultsMode: .data, isConnected: true, hasSelectedWorkspace: true, canAddRow: false,
            acceptsNewRows: true
        )
        #expect(Self.hidden(ready) == Self.hidden(busy))
        #expect(!Self.hidden(busy).contains(MainWindowToolbar.addRow))
        #expect(Self.enabled(MainWindowToolbar.addRow, ready))
        #expect(!Self.enabled(MainWindowToolbar.addRow, busy))
    }

    @Test("Filter stands on a table tab and nowhere else", arguments: tabKinds + [nil])
    func filterFollowsTheTableTab(tabKind: TabType?) {
        #expect(Self.hidden(Self.context(tabKind: tabKind)).contains(MainWindowToolbar.filter) == (tabKind != .table))
    }

    // The View menu's rule for Show Filter Bar: a mode without rows dims the item rather than moving the toolbar.
    @Test("Filter is live only where the table's rows can be filtered")
    func filterEnablementFollowsTheRowModes() {
        #expect(Self.enabled(MainWindowToolbar.filter, Self.context(tabKind: .table, resultsMode: .data)))
        #expect(Self.enabled(MainWindowToolbar.filter, Self.context(tabKind: .table, resultsMode: .json)))
        #expect(!Self.enabled(MainWindowToolbar.filter, Self.context(tabKind: .table, resultsMode: .structure)))
        #expect(!Self.enabled(MainWindowToolbar.filter, Self.context(tabKind: .table, resultsMode: .chart)))
        #expect(!Self.enabled(MainWindowToolbar.filter, Self.context(tabKind: .table, isConnected: false)))
        #expect(!Self.enabled(MainWindowToolbar.filter, Self.context(tabKind: .query)))
    }

    // An item the user dragged in from the palette is opt-in, so it stays where they put it and dims.
    @Test("The hidden set never reaches past the default set")
    func hiddenStaysInsideTheDefaultSet() {
        for context in Self.everyContext {
            #expect(Self.hidden(context).isSubset(of: ToolbarContextResolver.hideableIdentifiers))
        }
    }

    @Test("An item only the palette offers is never hidden")
    func paletteOnlyItemsAreNeverHidden() {
        let paletteOnly = Set(MainWindowToolbar.allowedItemIdentifiers)
            .subtracting(MainWindowToolbar.defaultItemIdentifiers)
        #expect(paletteOnly.contains(MainWindowToolbar.refresh))
        for context in Self.everyContext {
            #expect(Self.hidden(context).isDisjoint(with: paletteOnly))
        }
    }

    // Hiding a tracking separator would unhook the titlebar from a pane.
    @Test("No context hides a space or a tracking separator")
    func spacesAreNeverHidden() {
        var spaces: Set<NSToolbarItem.Identifier> = [.flexibleSpace, .space, .sidebarTrackingSeparator]
        if #available(macOS 14.0, *) {
            spaces.insert(.inspectorTrackingSeparator)
        }
        for context in Self.everyContext {
            #expect(Self.hidden(context).isDisjoint(with: spaces))
        }
    }

    // The activity area is where a connection that went away says so, and where Safe Mode is set.
    @Test("The window's own items are never hidden")
    func permanentItemsAreNeverHidden() {
        let permanent: Set<NSToolbarItem.Identifier> = [
            .toggleSidebar,
            MainWindowToolbar.backForwardGroup,
            MainWindowToolbar.activity,
            MainWindowToolbar.newTab,
            MainWindowToolbar.inspector,
        ]
        for context in Self.everyContext {
            #expect(Self.hidden(context).isDisjoint(with: permanent))
        }
    }

    @Test("Run and Stop stand on a query tab and nowhere else", arguments: tabKinds + [nil])
    func runAndStopFollowTheQueryTab(tabKind: TabType?) {
        let hidden = Self.hidden(Self.context(tabKind: tabKind))
        #expect(hidden.contains(MainWindowToolbar.run) == (tabKind != .query))
        #expect(hidden.contains(MainWindowToolbar.stop) == (tabKind != .query))
    }

    @Test("The view switcher stands where the tab kind has result views", arguments: tabKinds + [nil])
    func viewSwitcherFollowsTheTabKind(tabKind: TabType?) {
        let offersViews = tabKind == .table || tabKind == .query
        #expect(Self.hidden(Self.context(tabKind: tabKind)).contains(MainWindowToolbar.viewSwitcher) == !offersViews)
    }

    // MARK: - The anti-reflow rule

    // A keystroke or a run starting builds the key, compares it and moves nothing.
    @Test("Visibility ignores everything transient but whether a change is staged")
    func visibilityIgnoresTransientState() {
        let quiet = Self.context(tabKind: .query, pendingChange: .file)
        let busy = ToolbarContext(
            tabKind: .query,
            resultsMode: .data,
            isConnected: false,
            hasSelectedWorkspace: true,
            canToggleTrailingPane: false,
            pendingChange: .data,
            hasDataPendingChanges: true,
            blocksAllWrites: true,
            canAddRow: true,
            canRestorePreviousValues: true,
            canNavigateBack: true,
            canNavigateForward: true,
            hasQueryText: true,
            isQueryExecuting: true,
            isQueryStoppable: true
        )

        #expect(quiet.visibilityKey == busy.visibilityKey)
        #expect(Self.hidden(quiet) == Self.hidden(busy))
    }

    @Test("A staged change brings in the commit control and moves nothing else", arguments: [TabType.query, .table, .usersRoles])
    func stagedChangeShowsOnlySave(tabKind: TabType) {
        let idle = Self.hidden(Self.context(tabKind: tabKind))
        let staged = Self.hidden(Self.context(tabKind: tabKind, pendingChange: .data))
        #expect(idle.subtracting(staged) == [MainWindowToolbar.saveChanges])
        #expect(staged.isSubset(of: idle))
    }

    // Its pending change rises and falls with every keystroke, which would move the toolbar as the user typed.
    @Test("Create Table keeps its commit control whether or not it can commit yet")
    func createTableNeverMovesSave() {
        let draft = Self.context(tabKind: .createTable)
        let ready = Self.context(tabKind: .createTable, pendingChange: .createTable)
        #expect(Self.hidden(draft) == Self.hidden(ready))
        #expect(!Self.hidden(draft).contains(MainWindowToolbar.saveChanges))
    }

    @Test("A context built over a key carries that key back")
    func contextOverAKeyRoundTrips() {
        let key = ToolbarContext.VisibilityKey(
            tabKind: .createTable,
            resultsMode: .structure,
            supportsImport: true,
            acceptsNewRows: true,
            hasPendingChange: true
        )
        let context = ToolbarContext(
            key: key,
            isConnected: true,
            hasSelectedWorkspace: true,
            canToggleTrailingPane: true,
            pendingChange: .createTable,
            hasDataPendingChanges: false,
            blocksAllWrites: false,
            canAddRow: false,
            canRestorePreviousValues: false,
            canNavigateBack: false,
            canNavigateForward: false,
            hasQueryText: true,
            isQueryExecuting: true,
            isQueryStoppable: true
        )

        #expect(context.visibilityKey == key)
        #expect(context.pendingChange == .createTable)
        #expect(context.hasQueryText && context.isQueryExecuting && context.isQueryStoppable)
    }

    @Test("The results mode never moves an item", arguments: ResultsViewMode.allCases)
    func resultsModeNeverMovesAnything(mode: ResultsViewMode) {
        #expect(Self.hidden(Self.context(resultsMode: mode)) == Self.hidden(Self.context(resultsMode: .data)))
    }

    // MARK: - The commit verb

    // From the tab kind, never from what is staged, so a definition turning valid cannot relabel the control.
    @Test("The commit verb follows the tab kind", arguments: tabKinds + [nil])
    func commitVerbFollowsTheTabKind(tabKind: TabType?) {
        let expected: String
        switch tabKind {
        case .createTable:
            expected = String(localized: "Create Table")
        case .usersRoles:
            expected = String(localized: "Apply Changes")
        default:
            expected = String(localized: "Save Changes")
        }
        #expect(ToolbarContextResolver.commitVerb(for: tabKind) == expected)
    }

    @Test("The three commit verbs are distinct")
    func commitVerbsAreDistinct() {
        let verbs = Set([TabType.table, .createTable, .usersRoles].map { ToolbarContextResolver.commitVerb(for: $0) })
        #expect(verbs.count == 3)
    }

    @Test("Save counts what it writes, and falls back to its verb with no count", arguments: [
        (nil as Int?, "Save Changes"),
        (0, "Save Changes"),
        (1, "Save 1 Change"),
        (2, "Save 2 Changes"),
        (42, "Save 42 Changes"),
    ])
    func saveTitleCountsChanges(count: Int?, expected: String) {
        #expect(ToolbarContextResolver.commitTitle(for: .table, changeCount: count) == expected)
        #expect(ToolbarContextResolver.commitTitle(for: nil, changeCount: count) == expected)
    }

    // Each commits one thing, so a count there would be a number the reader cannot match to anything.
    @Test("Create Table and Apply Changes keep their verb whatever the count", arguments: [TabType.createTable, .usersRoles])
    func otherVerbsTakeNoCount(tabKind: TabType) {
        #expect(ToolbarContextResolver.commitTitle(for: tabKind, changeCount: 3) == ToolbarContextResolver.commitVerb(for: tabKind))
    }

    // MARK: - Per-kind sets

    @Test("An unsaved definition keeps its commit control")
    func createTableKeepsSaveChanges() {
        #expect(Self.hidden(Self.context(tabKind: .createTable)).contains(MainWindowToolbar.saveChanges) == false)
    }

    @Test("The kinds that can never stage a change lose the commit control", arguments: [
        TabType.serverDashboard, .insights, .tableHealth, .objectSource, .versionHistory, .tableListing,
        .routineDebug, .liveMessages,
    ])
    func readOnlyKindsHideSaveChanges(tabKind: TabType) {
        #expect(Self.hidden(Self.context(tabKind: tabKind)).contains(MainWindowToolbar.saveChanges))
    }

    @Test("A type's tab stages changes, so it keeps the commit control other object tabs lose")
    func typeTabKeepsSaveChanges() {
        let typeTab = ToolbarContext(
            tabKind: .objectSource,
            resultsMode: nil,
            isConnected: true,
            hasSelectedWorkspace: true,
            pendingChange: .structure,
            stagesObjectChanges: true
        )
        #expect(Self.hidden(typeTab).contains(MainWindowToolbar.saveChanges) == false)
        #expect(typeTab.visibilityKey.stagesObjectChanges)
    }

    @Test("The kinds that can stage a change show the commit control while one is staged", arguments: [
        TabType.query, .table, .createTable, .usersRoles, .erDiagram,
    ])
    func editableKindsKeepSaveChanges(tabKind: TabType) {
        let staged = Self.context(tabKind: tabKind, pendingChange: .data)
        #expect(Self.hidden(staged).contains(MainWindowToolbar.saveChanges) == false)
    }

    @Test("With nothing staged the commit control leaves every kind but Create Table", arguments: tabKinds + [nil])
    func nothingStagedHidesSaveChanges(tabKind: TabType?) {
        let hidden = Self.hidden(Self.context(tabKind: tabKind))
        #expect(hidden.contains(MainWindowToolbar.saveChanges) == (tabKind != .createTable))
    }

    @Test("A window with no selected tab keeps only the items that need none")
    func noSelectedTabHidesTheTabCommands() {
        #expect(
            Self.hidden(Self.context(tabKind: nil)) == [
                MainWindowToolbar.viewSwitcher, MainWindowToolbar.run, MainWindowToolbar.stop, MainWindowToolbar.filter,
                MainWindowToolbar.addRow, MainWindowToolbar.saveChanges,
            ]
        )
    }

    // MARK: - The prominent action

    @Test("Run is the prominent action on a query tab with nothing staged")
    func runIsProminentOnAQueryTab() {
        #expect(ToolbarContextResolver.prominentItem(for: Self.context(tabKind: .query)) == MainWindowToolbar.run)
    }

    @Test("Staged changes take the prominent slot from Run", arguments: [
        PendingChangeKind.data, .structure, .principals,
    ])
    func stagedChangesTakeTheSlot(change: PendingChangeKind) {
        let context = Self.context(tabKind: .query, pendingChange: change)
        #expect(ToolbarContextResolver.prominentItem(for: context) == MainWindowToolbar.saveChanges)
    }

    // Saving the file is on Command-S either way, and running is what a query tab is for.
    @Test("A dirty query file leaves Run prominent")
    func dirtyQueryFileKeepsRun() {
        let context = Self.context(tabKind: .query, pendingChange: .file)
        #expect(ToolbarContextResolver.prominentItem(for: context) == MainWindowToolbar.run)
    }

    @Test("A table with staged edits makes Save prominent, and one without has no prominent action")
    func tableProminence() {
        #expect(
            ToolbarContextResolver.prominentItem(for: Self.context(tabKind: .table, pendingChange: .data))
                == MainWindowToolbar.saveChanges
        )
        #expect(ToolbarContextResolver.prominentItem(for: Self.context(tabKind: .table)) == nil)
    }

    // Its pending change rises and falls with every keystroke, which would restyle the control as the user typed.
    @Test("Create Table keeps its commit verb prominent whether or not it can commit yet")
    func createTableIsAlwaysProminent() {
        for change in [PendingChangeKind.createTable, nil] {
            let context = Self.context(tabKind: .createTable, pendingChange: change)
            #expect(ToolbarContextResolver.prominentItem(for: context) == MainWindowToolbar.saveChanges)
        }
    }

    @Test("Nothing is prominent where there is nothing to do", arguments: [
        TabType.serverDashboard, .insights, .tableHealth, .erDiagram, .tableListing, .liveMessages,
    ])
    func nothingProminentWithoutWork(tabKind: TabType) {
        #expect(ToolbarContextResolver.prominentItem(for: Self.context(tabKind: tabKind)) == nil)
    }

    @Test("A window with no tab has no prominent action")
    func noProminenceWithoutATab() {
        #expect(ToolbarContextResolver.prominentItem(for: Self.context(tabKind: nil)) == nil)
    }

    @Test("The prominent action overflows after every other command")
    func prominentPriorityRanksAboveHigh() {
        #expect(NSToolbarItem.VisibilityPriority.prominent.rawValue > NSToolbarItem.VisibilityPriority.high.rawValue)
        #expect(NSToolbarItem.VisibilityPriority.prominent.rawValue < NSToolbarItem.VisibilityPriority.user.rawValue)
    }

    // MARK: - Enablement

    // The editor bar's rule it replaces: one run at a time, from a connected query tab with something to run.
    @Test("Run needs a session, a query tab, some text and an idle tab")
    func runTruthTable() {
        for tabKind in [TabType.query, .table] {
            for isConnected in [true, false] {
                for hasQueryText in [true, false] {
                    for isQueryExecuting in [true, false] {
                        let context = Self.context(
                            tabKind: tabKind,
                            isConnected: isConnected,
                            hasQueryText: hasQueryText,
                            isQueryExecuting: isQueryExecuting
                        )
                        let expected = tabKind == .query && isConnected && hasQueryText && !isQueryExecuting
                        #expect(Self.enabled(MainWindowToolbar.run, context) == expected)
                    }
                }
            }
        }
    }

    // A batch whose COMMIT is on the wire cannot be taken back, so Stop does not offer to.
    @Test("Stop answers while the tab's run can still be stopped")
    func stopFollowsTheRun() {
        #expect(!Self.enabled(MainWindowToolbar.stop, Self.context(tabKind: .query)))
        #expect(!Self.enabled(MainWindowToolbar.stop, Self.context(tabKind: .query, isQueryExecuting: true)))
        #expect(Self.enabled(
            MainWindowToolbar.stop,
            Self.context(tabKind: .query, isQueryExecuting: true, isQueryStoppable: true)
        ))
    }

    @Test("Run and Stop are never both live")
    func runAndStopAreExclusive() {
        for isQueryExecuting in [true, false] {
            for isQueryStoppable in [true, false] {
                let context = Self.context(
                    tabKind: .query,
                    hasQueryText: true,
                    isQueryExecuting: isQueryExecuting,
                    isQueryStoppable: isQueryStoppable
                )
                #expect(!(Self.enabled(MainWindowToolbar.run, context) && Self.enabled(MainWindowToolbar.stop, context)))
            }
        }
    }

    // A connection that is down still names itself there and offers Safe Mode, so the area answers in every phase.
    @Test("The activity area and the view switcher answer while a connection is on screen")
    func activityAnswersWithoutASession() {
        for identifier in [MainWindowToolbar.activity, MainWindowToolbar.viewSwitcher] {
            #expect(Self.enabled(identifier, Self.context(isConnected: false)))
            let empty = ToolbarContext(tabKind: nil, hasSelectedWorkspace: false)
            #expect(!Self.enabled(identifier, empty))
        }
    }

    @Test("A window with no connection answers only for the sidebar")
    func emptyWindowDisablesEverything() {
        let context = ToolbarContext(tabKind: nil, hasSelectedWorkspace: false)
        for identifier in Self.defaultItems where identifier != .toggleSidebar {
            #expect(!Self.enabled(identifier, context), "\(identifier.rawValue) answered with nothing on screen")
        }
    }

    @Test("Show Results answers on a query tab and nowhere else", arguments: tabKinds)
    func showResultsIsQueryOnly(tabKind: TabType) {
        #expect(Self.enabled(MainWindowToolbar.results, Self.context(tabKind: tabKind)) == (tabKind == .query))
    }

    // A connection that drops with the pane open must still be able to close it.
    @Test("The trailing-pane toggle follows whether the pane can be toggled")
    func trailingPaneToggleFollowsItsOwnRule() {
        #expect(!Self.enabled(MainWindowToolbar.inspector, Self.context(isConnected: false)))

        let context = ToolbarContext(
            tabKind: .table,
            isConnected: false,
            hasSelectedWorkspace: true,
            canToggleTrailingPane: true
        )
        #expect(Self.enabled(MainWindowToolbar.inspector, context))
    }

    @Test("An identifier the toolbar does not vend does not answer")
    func unknownIdentifiersDoNotAnswer() {
        #expect(!Self.enabled(NSToolbarItem.Identifier("com.TablePro.toolbar.nothingAtAll"), Self.context()))
    }

    @Test("The commit control answers only over staged work a safe mode allows")
    func commitControlGating() {
        #expect(!Self.enabled(MainWindowToolbar.saveChanges, Self.context()))
        #expect(Self.enabled(MainWindowToolbar.saveChanges, Self.context(pendingChange: .data)))

        let blocked = ToolbarContext(
            tabKind: .table,
            isConnected: true,
            hasSelectedWorkspace: true,
            pendingChange: .data,
            blocksAllWrites: true
        )
        #expect(!Self.enabled(MainWindowToolbar.saveChanges, blocked))
    }
}
