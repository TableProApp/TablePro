//
//  ToolbarContext.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// A value snapshot keeps toolbar validation independent of the live session.
internal struct ToolbarContext: Equatable {
    // A newly opened window can have no selected tab.
    internal let tabKind: TabType?
    internal let resultsMode: ResultsViewMode?

    // A running query does not make the session unavailable.
    internal let isConnected: Bool
    // A connection is on screen, whether or not it has finished connecting.
    internal let hasSelectedWorkspace: Bool
    internal let canToggleTrailingPane: Bool

    internal let pendingChange: PendingChangeKind?
    // Dirty query files enable Save but have no data edits to preview.
    internal let hasDataPendingChanges: Bool
    internal let blocksAllWrites: Bool

    internal let canAddRow: Bool
    internal let canRestorePreviousValues: Bool
    internal let canNavigateBack: Bool
    internal let canNavigateForward: Bool

    internal let hasQueryText: Bool
    // The selected tab's run, which is the one Run and Stop act on.
    internal let isQueryExecuting: Bool
    internal let isQueryStoppable: Bool

    internal let supportsImport: Bool

    // A table tab whose rows this session may insert into, which is where Add Row stands.
    internal let acceptsNewRows: Bool

    // A type's tab queues changes the commit control saves; every other object tab only reads.
    internal let stagesObjectChanges: Bool

    // Whether the Routine Debugger module puts its controls in the toolbar at all.
    internal let showsDebugItems: Bool
    // What the selected debug tab can do now; empty and false everywhere else.
    internal let debugCommands: Set<PluginDebugCommand>
    internal let canStopDebugging: Bool
    internal let isPresentingSheet: Bool

    // Only these facts may change the toolbar layout or labels. The results mode is here so a switch re-reads the view
    // switcher at once. Whether anything is staged is the one transient fact: the commit control shows only then.
    internal struct VisibilityKey: Equatable {
        internal let tabKind: TabType?
        internal let resultsMode: ResultsViewMode?
        internal let supportsImport: Bool
        internal var acceptsNewRows = false
        internal var stagesObjectChanges = false
        internal var showsDebugItems = false
        internal var hasPendingChange = false
    }

    internal var visibilityKey: VisibilityKey {
        VisibilityKey(
            tabKind: tabKind,
            resultsMode: resultsMode,
            supportsImport: supportsImport,
            acceptsNewRows: acceptsNewRows,
            stagesObjectChanges: stagesObjectChanges,
            showsDebugItems: showsDebugItems,
            hasPendingChange: pendingChange != nil
        )
    }

    internal init(
        tabKind: TabType? = nil,
        resultsMode: ResultsViewMode? = nil,
        isConnected: Bool = false,
        hasSelectedWorkspace: Bool = false,
        canToggleTrailingPane: Bool = false,
        pendingChange: PendingChangeKind? = nil,
        hasDataPendingChanges: Bool = false,
        blocksAllWrites: Bool = false,
        canAddRow: Bool = false,
        canRestorePreviousValues: Bool = false,
        canNavigateBack: Bool = false,
        canNavigateForward: Bool = false,
        hasQueryText: Bool = false,
        isQueryExecuting: Bool = false,
        isQueryStoppable: Bool = false,
        supportsImport: Bool = false,
        acceptsNewRows: Bool = false,
        stagesObjectChanges: Bool = false,
        showsDebugItems: Bool = false,
        debugCommands: Set<PluginDebugCommand> = [],
        canStopDebugging: Bool = false,
        isPresentingSheet: Bool = false
    ) {
        self.tabKind = tabKind
        self.resultsMode = resultsMode
        self.isConnected = isConnected
        self.hasSelectedWorkspace = hasSelectedWorkspace
        self.canToggleTrailingPane = canToggleTrailingPane
        self.pendingChange = pendingChange
        self.hasDataPendingChanges = hasDataPendingChanges
        self.blocksAllWrites = blocksAllWrites
        self.canAddRow = canAddRow
        self.canRestorePreviousValues = canRestorePreviousValues
        self.canNavigateBack = canNavigateBack
        self.canNavigateForward = canNavigateForward
        self.hasQueryText = hasQueryText
        self.isQueryExecuting = isQueryExecuting
        self.isQueryStoppable = isQueryStoppable
        self.supportsImport = supportsImport
        self.acceptsNewRows = acceptsNewRows
        self.stagesObjectChanges = stagesObjectChanges
        self.showsDebugItems = showsDebugItems
        self.debugCommands = debugCommands
        self.canStopDebugging = canStopDebugging
        self.isPresentingSheet = isPresentingSheet
    }

    // Over a key the caller already computed, so the slow-moving facts are read once per context.
    internal init(
        key: VisibilityKey,
        isConnected: Bool,
        hasSelectedWorkspace: Bool,
        canToggleTrailingPane: Bool,
        pendingChange: PendingChangeKind?,
        hasDataPendingChanges: Bool,
        blocksAllWrites: Bool,
        canAddRow: Bool,
        canRestorePreviousValues: Bool,
        canNavigateBack: Bool,
        canNavigateForward: Bool,
        hasQueryText: Bool = false,
        isQueryExecuting: Bool = false,
        isQueryStoppable: Bool = false,
        debugCommands: Set<PluginDebugCommand> = [],
        canStopDebugging: Bool = false,
        isPresentingSheet: Bool = false
    ) {
        self.init(
            tabKind: key.tabKind,
            resultsMode: key.resultsMode,
            isConnected: isConnected,
            hasSelectedWorkspace: hasSelectedWorkspace,
            canToggleTrailingPane: canToggleTrailingPane,
            pendingChange: pendingChange,
            hasDataPendingChanges: hasDataPendingChanges,
            blocksAllWrites: blocksAllWrites,
            canAddRow: canAddRow,
            canRestorePreviousValues: canRestorePreviousValues,
            canNavigateBack: canNavigateBack,
            canNavigateForward: canNavigateForward,
            hasQueryText: hasQueryText,
            isQueryExecuting: isQueryExecuting,
            isQueryStoppable: isQueryStoppable,
            supportsImport: key.supportsImport,
            acceptsNewRows: key.acceptsNewRows,
            stagesObjectChanges: key.stagesObjectChanges,
            showsDebugItems: key.showsDebugItems,
            debugCommands: debugCommands,
            canStopDebugging: canStopDebugging,
            isPresentingSheet: isPresentingSheet
        )
    }
}
