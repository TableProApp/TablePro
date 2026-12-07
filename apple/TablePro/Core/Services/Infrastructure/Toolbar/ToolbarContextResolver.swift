//
//  ToolbarContextResolver.swift
//  TablePro
//

import AppKit
import TableProPluginKit

// Transient state only dims controls. The one exception is a change being staged, which brings in the commit control.
internal enum ToolbarContextResolver {
    // Only the default items hide; one the user added from the palette (Refresh among them) stays and dims.
    internal static let hideableIdentifiers = Set(MainWindowToolbar.defaultItemIdentifiers)

    // The debug controls belong to their module, so all of them, the palette's steps included, may leave the titlebar
    // while it is on; with it off none is vended.
    internal static func hideableItems(showsDebugItems: Bool) -> Set<NSToolbarItem.Identifier> {
        showsDebugItems ? hideableIdentifiers.union(MainWindowToolbar.debugItemIdentifiers) : hideableIdentifiers
    }

    // Constrain hiding here so callers cannot remove user-added items.
    internal static func visibility(for key: ToolbarContext.VisibilityKey) -> ToolbarVisibility {
        ToolbarVisibility(
            hidden: contextualHidden(key).intersection(hideableItems(showsDebugItems: key.showsDebugItems))
        )
    }

    // Use the tab kind so editing cannot change the label width.
    internal static func commitVerb(for tabKind: TabType?) -> String {
        switch tabKind {
        case .createTable:
            String(localized: "Create Table")
        case .usersRoles:
            String(localized: "Apply Changes")
        case .query, .table, .erDiagram, .serverDashboard, .insights, .tableHealth, .objectSource, .versionHistory,
             .tableListing, .routineDebug, .liveMessages, nil:
            String(localized: "Save Changes")
        }
    }

    // The prominent control's title. Only Save counts: Create Table and Apply Changes each commit one thing. Two keys
    // rather than inflection markup, which reads verbatim when a catalog lacks it.
    internal static func commitTitle(for tabKind: TabType?, changeCount: Int?) -> String {
        guard let changeCount, changeCount > 0, tabKind != .createTable, tabKind != .usersRoles else {
            return commitVerb(for: tabKind)
        }
        return changeCount == 1
            ? String(localized: "Save 1 Change")
            : String(format: String(localized: "Save %lld Changes"), Int64(changeCount))
    }

    // The one prominent action. A dirty query file does not take Run's place: Save is on Command-S either way, and Run is
    // what that tab is for. Create Table keeps its commit verb prominent throughout, since its pending change rises and
    // falls with every keystroke.
    internal static func prominentItem(for context: ToolbarContext) -> NSToolbarItem.Identifier? {
        guard context.contentMode == .browse, let tabKind = context.tabKind else { return nil }
        if tabKind == .createTable { return MainWindowToolbar.saveChanges }
        if let pendingChange = context.pendingChange, pendingChange != .file { return MainWindowToolbar.saveChanges }
        if tabKind == .query { return MainWindowToolbar.run }
        return context.pendingChange == nil ? nil : MainWindowToolbar.saveChanges
    }

    private static func contextualHidden(_ key: ToolbarContext.VisibilityKey) -> Set<NSToolbarItem.Identifier> {
        var hidden: Set<NSToolbarItem.Identifier> = []

        // The debug controls exist only while the module is on, and mean something only over a debug tab.
        if key.contentMode == .agent || (key.tabKind != nil && key.tabKind != .routineDebug) {
            hidden.formUnion(MainWindowToolbar.debugItemIdentifiers)
        }

        switch key.contentMode {
        case .agent:
            // Agent mode mounts no browse views to update these controls.
            hidden.formUnion([
                MainWindowToolbar.filter,
                MainWindowToolbar.saveChanges,
                MainWindowToolbar.viewSwitcher,
                MainWindowToolbar.run,
                MainWindowToolbar.stop,
            ])
            return hidden
        case .browse:
            hidden.formUnion(browseHidden(key))
            return hidden
        }
    }

    private static func browseHidden(_ key: ToolbarContext.VisibilityKey) -> Set<NSToolbarItem.Identifier> {
        var hidden: Set<NSToolbarItem.Identifier> = []
        if ToolbarViewSwitcherState.baseModes(for: key.tabKind) == nil {
            hidden.insert(MainWindowToolbar.viewSwitcher)
        }
        if key.tabKind != .query {
            hidden.formUnion([MainWindowToolbar.run, MainWindowToolbar.stop])
        }
        // Only a table tab has a filter bar; a mode without rows dims the item rather than moving the toolbar.
        if key.tabKind != .table {
            hidden.insert(MainWindowToolbar.filter)
        }
        // With nothing to save there is no primary action. Create Table keeps it: its change comes and goes per keystroke.
        if !key.hasPendingChange, key.tabKind != .createTable {
            hidden.insert(MainWindowToolbar.saveChanges)
        }
        guard let tabKind = key.tabKind else { return hidden }
        switch tabKind {
        case .objectSource where key.stagesObjectChanges:
            break
        case .serverDashboard, .insights, .tableHealth, .objectSource, .versionHistory, .tableListing, .routineDebug,
             .liveMessages:
            // None of these can stage a change, so the commit control could only ever be dim.
            hidden.insert(MainWindowToolbar.saveChanges)
        case .query, .table, .createTable, .usersRoles, .erDiagram:
            break
        }
        return hidden
    }

    // Agent mode mounts no browse content. `MenuContentModeParityTests` holds these to the menu bar's `agentModeSelectors`.
    private static let browseContentIdentifiers: Set<NSToolbarItem.Identifier> = [
        MainWindowToolbar.refresh,
        MainWindowToolbar.saveChanges,
        MainWindowToolbar.run,
        MainWindowToolbar.stop,
        MainWindowToolbar.addRow,
        MainWindowToolbar.restorePreviousValues,
        MainWindowToolbar.previewSQL,
        MainWindowToolbar.results,
        MainWindowToolbar.filter,
        MainWindowToolbar.history,
        MainWindowToolbar.newTab,
        MainWindowToolbar.quickSwitcher,
        MainWindowToolbar.exportTables,
        MainWindowToolbar.importTables,
        MainWindowToolbar.navigateBack,
        MainWindowToolbar.navigateForward,
    ]

    // The same commands as the menu bar's `sheetCommandSelectors`: a window with a sheet attached takes no second one.
    private static let sheetCommandIdentifiers: Set<NSToolbarItem.Identifier> = [
        MainWindowToolbar.saveChanges,
        MainWindowToolbar.previewSQL,
        MainWindowToolbar.exportTables,
        MainWindowToolbar.importTables,
        MainWindowToolbar.restorePreviousValues,
    ]

    // The `default:` is false: an unconditional true left Query History live and inert over a window that never connected.
    internal static func isEnabled(
        _ identifier: NSToolbarItem.Identifier,
        context: ToolbarContext
    ) -> Bool {
        if context.contentMode == .agent, browseContentIdentifiers.contains(identifier) { return false }
        if context.isPresentingSheet, sheetCommandIdentifiers.contains(identifier) { return false }
        switch identifier {
        case MainWindowToolbar.activity, MainWindowToolbar.viewSwitcher:
            // Each control inside answers for itself as the item validates.
            return context.hasSelectedWorkspace
        case MainWindowToolbar.run:
            // The editor bar's rule it replaces: one run at a time, from a tab with something to run.
            return context.isConnected && context.tabKind == .query && context.hasQueryText && !context.isQueryExecuting
        case MainWindowToolbar.stop:
            return context.isQueryExecuting && context.isQueryStoppable
        case MainWindowToolbar.refresh:
            return context.isConnected
        case MainWindowToolbar.saveChanges:
            return context.pendingChange != nil && context.isConnected && !context.blocksAllWrites
        case MainWindowToolbar.inspector:
            // A disconnected window must still let the user close its inspector.
            return context.canToggleTrailingPane
        case MainWindowToolbar.addRow:
            return context.isConnected && context.canAddRow
        case MainWindowToolbar.restorePreviousValues:
            return context.isConnected && context.canRestorePreviousValues
        case MainWindowToolbar.navigateBack:
            return context.isConnected && context.canNavigateBack
        case MainWindowToolbar.navigateForward:
            return context.isConnected && context.canNavigateForward
        case MainWindowToolbar.previewSQL:
            return context.isConnected && context.hasDataPendingChanges
        case MainWindowToolbar.results:
            // Only query tabs have a results pane to toggle.
            return context.isConnected && context.tabKind == .query
        case MainWindowToolbar.filter:
            // The View menu's rule for Show Filter Bar.
            return context.isConnected && context.tabKind == .table && context.resultsMode?.showsRowFilters == true
        case MainWindowToolbar.history:
            return context.isConnected
        case MainWindowToolbar.exportTables, MainWindowToolbar.newTab, MainWindowToolbar.quickSwitcher:
            return context.isConnected
        case MainWindowToolbar.importTables:
            return context.isConnected && !context.blocksAllWrites && context.supportsImport
        case MainWindowToolbar.debugContinue:
            return context.debugCommands.contains(.continueExecution)
        case MainWindowToolbar.debugStepOver:
            return context.debugCommands.contains(.stepOver)
        case MainWindowToolbar.debugStepInto:
            return context.debugCommands.contains(.stepInto)
        case MainWindowToolbar.debugStepOut:
            return context.debugCommands.contains(.stepOut)
        case MainWindowToolbar.debugStop:
            return context.canStopDebugging
        default:
            return false
        }
    }
}
