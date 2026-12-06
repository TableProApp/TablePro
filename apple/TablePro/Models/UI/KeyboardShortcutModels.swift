import AppKit
import os
import SwiftUI

// The focused responder resolves a combo (Cmd-[ pages the grid and outdents the editor), so two actions conflict only when their contexts can be active at once.
enum ShortcutContext: String {
    case global
    case editor
    case dataGrid

    // Editor and grid may share a combo: the editor's local key monitor takes it while the editor has focus.
    func overlaps(_ other: ShortcutContext) -> Bool {
        self == .global || other == .global || self == other
    }
}

enum ShortcutCategory: String, Codable, CaseIterable, Identifiable {
    case editor
    case dataGrid
    case navigation
    case connections
    case debug

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .editor: return String(localized: "Editor & Query")
        case .dataGrid: return String(localized: "Data Grid")
        case .navigation: return String(localized: "Navigation")
        case .connections: return String(localized: "Connections")
        case .debug: return String(localized: "Debug")
        }
    }
}

enum ShortcutAction: String, Codable, CaseIterable, Identifiable {
    // Connections
    case manageConnections
    case newConnection
    case openDatabase
    case switchConnection
    case moveTabToConnection
    case showServerDashboard
    case showQueryInsights
    case commitTransaction
    case rollbackTransaction

    // Editor & Query
    case openFile
    case saveChanges
    case saveAs
    case copyPath
    case copyRelativePath
    case executeQuery
    case executeAllStatements
    case executeQueryWithoutLimit
    case cancelQuery
    case explainQuery
    case formatQuery
    case removeInvisibleCharacters
    case foldAll
    case unfoldAll
    case toggleFold
    case previousStatement
    case nextStatement
    case runStatementAndAdvance
    case previewSQL
    case find
    case findAndReplace
    case findNext
    case findPrevious
    case useSelectionForFind
    case aiReviewQuery
    case aiExplainQuery
    case aiOptimizeQuery

    // Data Grid
    case undo
    case redo
    case cut
    case copy
    case copyCellValue
    case copyRowsExplicit
    case copyWithHeaders
    case copyAsJson
    case copyAsCsv
    case copyAsCsvWithHeaders
    case copyAsMarkdown
    case copyAsInClause
    case copyAsInsert
    case copyAsUpdate
    case paste
    case delete
    case selectAll
    case clearSelection
    case addRow
    case duplicateRow
    case setValueEmpty
    case setValueNull
    case setValueDefault
    case generateUUIDv4
    case generateUUIDv7
    case setCellsToValue
    case restorePreviousValues
    case truncateTable
    case toggleHeaderRow
    case previewFKReference
    case openValueEditor
    case saveAsFavorite
    case previousPage
    case nextPage
    case firstPage
    case lastPage
    case refresh
    case export
    case exportResults
    case importData
    case jumpToColumn

    // Navigation
    case navigateBack
    case navigateForward
    case newTab
    case closeTab
    case closeOtherTabs
    case closeTabsForOtherDatabases
    case closeAllTabs
    case reopenClosedTab
    case pinTab
    case renameTab
    case quickSwitcher
    case toggleTableBrowser
    case showTablesList
    case showFavoritesList
    case toggleInspector
    case toggleAssistant
    case toggleAgentMode
    case newAgentSession
    case openAgentSession
    case closeAgentSession
    case deleteAgentSession
    case newAIConversation
    case toggleFilters
    case toggleHistory
    case toggleResults
    case showDataView
    case showStructureView
    case showJSONView
    case showChartView
    case showMapView
    case showOutputView
    case previousResultTab
    case nextResultTab
    case pinResultTab
    case closeResultTab
    case focusConnections
    case focusSidebarSearch
    case focusObjectList
    case focusEditor
    case focusResults
    case focusInspector
    case focusAssistant
    case showPreviousTab
    case showNextTab
    case switchToRecentTab
    case switchToLeastRecentTab
    case showPreviousWindowTab
    case showNextWindowTab
    case toggleWorkspaceRail
    case toggleTabBar
    case showPreviousWorkspace
    case showNextWorkspace

    // Debug, listed only while the Routine Debugger module is on
    case debugContinue
    case debugStepOver
    case debugStepInto
    case debugStepOut
    case toggleBreakpoint

    var id: String { rawValue }

    var category: ShortcutCategory {
        switch self {
        case .manageConnections, .newConnection, .openDatabase, .switchConnection, .moveTabToConnection,
             .showServerDashboard, .showQueryInsights, .commitTransaction, .rollbackTransaction:
            return .connections
        case .openFile, .saveChanges, .saveAs, .copyPath, .copyRelativePath,
             .executeQuery, .executeAllStatements, .executeQueryWithoutLimit, .cancelQuery, .explainQuery, .formatQuery,
             .removeInvisibleCharacters, .foldAll, .unfoldAll, .toggleFold,
             .previousStatement, .nextStatement, .runStatementAndAdvance,
             .previewSQL, .find, .findAndReplace, .findNext, .findPrevious, .useSelectionForFind,
             .aiReviewQuery, .aiExplainQuery, .aiOptimizeQuery:
            return .editor
        case .undo, .redo, .cut, .copy, .copyCellValue, .copyRowsExplicit, .copyWithHeaders, .copyAsJson,
             .copyAsCsv, .copyAsCsvWithHeaders, .copyAsMarkdown, .copyAsInClause, .copyAsInsert, .copyAsUpdate,
             .paste, .delete, .selectAll, .clearSelection, .addRow, .duplicateRow,
             .setValueEmpty, .setValueNull, .setValueDefault, .generateUUIDv4, .generateUUIDv7, .setCellsToValue,
             .restorePreviousValues,
             .truncateTable, .toggleHeaderRow, .previewFKReference, .openValueEditor, .saveAsFavorite, .previousPage,
             .nextPage, .firstPage, .lastPage, .refresh, .export, .exportResults, .importData, .jumpToColumn:
            return .dataGrid
        case .navigateBack, .navigateForward,
             .newTab, .closeTab, .closeOtherTabs, .closeTabsForOtherDatabases, .closeAllTabs,
             .reopenClosedTab, .pinTab, .renameTab, .quickSwitcher, .toggleTableBrowser,
             .showTablesList, .showFavoritesList,
             .toggleInspector, .toggleAssistant, .toggleAgentMode, .toggleFilters, .toggleHistory, .toggleResults,
             .showDataView, .showStructureView, .showJSONView, .showChartView, .showMapView, .showOutputView,
             .newAgentSession, .openAgentSession, .closeAgentSession, .deleteAgentSession, .newAIConversation,
             .previousResultTab,
             .nextResultTab, .pinResultTab, .closeResultTab, .focusConnections, .focusSidebarSearch,
             .focusObjectList, .focusEditor, .focusResults, .focusInspector, .focusAssistant,
             .showPreviousTab, .showNextTab, .switchToRecentTab, .switchToLeastRecentTab,
             .showPreviousWindowTab, .showNextWindowTab,
             .toggleWorkspaceRail, .toggleTabBar, .showPreviousWorkspace, .showNextWorkspace:
            return .navigation
        case .debugContinue, .debugStepOver, .debugStepInto, .debugStepOut, .toggleBreakpoint:
            return .debug
        }
    }

    var module: AppModule? {
        Self.routineDebuggerActions.contains(self) ? .routineDebugger : nil
    }

    private static let routineDebuggerActions: Set<ShortcutAction> = [
        .debugContinue, .debugStepOver, .debugStepInto, .debugStepOut, .toggleBreakpoint,
    ]

    // An action of a module that is off has no row, no menu item and no say in a conflict.
    func isAvailable(enabledModules: Set<AppModule>) -> Bool {
        module.map { enabledModules.contains($0) } ?? true
    }

    static func settingsRows(in category: ShortcutCategory, enabledModules: Set<AppModule>) -> [ShortcutAction] {
        allCases.filter { $0.category == category && $0.isAvailable(enabledModules: enabledModules) }
    }

    // A command that dispatches to whichever surface has focus must be .global, or AppKit blanks one of the two menu items that end up sharing its combo.
    var context: ShortcutContext {
        switch self {
        case .find, .findAndReplace, .findNext, .findPrevious, .useSelectionForFind:
            return .global
        case .executeQuery, .executeAllStatements, .executeQueryWithoutLimit,
             .cancelQuery, .explainQuery, .formatQuery, .removeInvisibleCharacters, .foldAll, .unfoldAll,
             .toggleFold, .previousStatement, .nextStatement, .runStatementAndAdvance,
             .previewSQL, .aiReviewQuery, .aiExplainQuery, .aiOptimizeQuery:
            return .editor
        case .previousPage, .nextPage, .firstPage, .lastPage, .addRow, .duplicateRow,
             .setValueEmpty, .setValueNull, .setValueDefault, .generateUUIDv4, .generateUUIDv7, .setCellsToValue,
             .delete, .truncateTable, .previewFKReference, .openValueEditor, .saveAsFavorite,
             .copyRowsExplicit, .copyWithHeaders, .copyAsJson, .toggleFilters, .jumpToColumn,
             .copyCellValue, .copyAsCsv, .copyAsCsvWithHeaders, .copyAsMarkdown, .copyAsInClause,
             .copyAsInsert, .copyAsUpdate,
             // Named so it never falls to default: and .global, which would let the recorder call a grid combo free for it.
             .restorePreviousValues:
            return .dataGrid
        default:
            return .global
        }
    }

    var switchesRecentTabs: Bool {
        self == .switchToRecentTab || self == .switchToLeastRecentTab
    }

    // The grid reads this key in keyDown, so its menu item has no equivalent: Option-Return breaks a line in a text field, and AppKit hands an equivalent to the menu first.
    var isReadByFocusedGrid: Bool {
        self == .openValueEditor
    }

    // A key the focused grid reads loses to any menu key equivalent, whatever surface that item acts on.
    func contends(with other: ShortcutAction) -> Bool {
        isReadByFocusedGrid || other.isReadByFocusedGrid || context.overlaps(other.context)
    }

    // The focused grid reads a bare key only for this action; nothing dispatches one for Delete or Clear Selection.
    var allowsBareKey: Bool {
        self == .previewFKReference
    }

    func accepts(_ key: BoundKey) -> Bool {
        if key.command || key.control || key.isFunctionKey {
            return true
        }
        if key == KeyboardSettings.defaultShortcuts[self] {
            return true
        }
        guard key.isBareRecordable else { return false }
        return key.hasModifier || allowsBareKey
    }

    var modifierRefusal: String {
        self == .previewFKReference
            ? String(localized: "Use ⌘ or ⌃, Space, or a function key.")
            : String(localized: "Add ⌘ or ⌃ to this shortcut.")
    }

    var displayName: String {
        switch self {
        case .manageConnections: return String(localized: "Manage Connections")
        case .newConnection: return String(localized: "New Connection")
        case .executeQuery: return String(localized: "Execute Query")
        case .executeAllStatements: return String(localized: "Execute All Statements")
        case .executeQueryWithoutLimit: return String(localized: "Execute Query Without Limit")
        case .cancelQuery: return String(localized: "Cancel Query")
        case .navigateBack: return String(localized: "Back")
        case .navigateForward: return String(localized: "Forward")
        case .newTab: return String(localized: "New Tab")
        case .openDatabase: return String(localized: "Open Database")
        case .openFile: return String(localized: "Open File")
        case .switchConnection: return String(localized: "Switch Connection")
        case .moveTabToConnection: return String(localized: "Move Tab to Connection")
        case .showServerDashboard: return String(localized: "Server Dashboard")
        case .showQueryInsights: return String(localized: "Query Insights")
        case .commitTransaction: return String(localized: "Commit Transaction")
        case .rollbackTransaction: return String(localized: "Roll Back Transaction")
        case .saveChanges: return String(localized: "Save Changes")
        case .saveAs: return String(localized: "Save As")
        case .copyPath: return String(localized: "Copy Path")
        case .copyRelativePath: return String(localized: "Copy Relative Path")
        case .previewSQL: return String(localized: "Preview SQL")
        case .closeTab: return String(localized: "Close Tab")
        case .closeOtherTabs: return String(localized: "Close Other Tabs")
        case .closeTabsForOtherDatabases: return String(localized: "Close Tabs for Other Databases")
        case .closeAllTabs: return String(localized: "Close All Tabs")
        case .reopenClosedTab: return String(localized: "Reopen Closed Tab")
        case .pinTab: return String(localized: "Pin Tab")
        case .renameTab: return String(localized: "Rename Tab")
        case .refresh: return String(localized: "Refresh")
        case .explainQuery: return String(localized: "Explain Query")
        case .formatQuery: return String(localized: "Format Query")
        case .removeInvisibleCharacters: return String(localized: "Remove Invisible Characters")
        case .foldAll: return String(localized: "Fold All")
        case .unfoldAll: return String(localized: "Unfold All")
        case .toggleFold: return String(localized: "Toggle Fold")
        case .previousStatement: return String(localized: "Previous Statement")
        case .nextStatement: return String(localized: "Next Statement")
        case .runStatementAndAdvance: return String(localized: "Run Statement and Advance")
        case .find: return String(localized: "Find")
        case .findAndReplace: return String(localized: "Find and Replace")
        case .findNext: return String(localized: "Find Next")
        case .findPrevious: return String(localized: "Find Previous")
        case .useSelectionForFind: return String(localized: "Use Selection for Find")
        case .export: return String(localized: "Export Tables")
        case .exportResults: return String(localized: "Export Results")
        case .importData: return String(localized: "Import")
        case .jumpToColumn: return String(localized: "Jump to Column")
        case .quickSwitcher: return String(localized: "Open Quickly")
        case .previousPage: return String(localized: "Previous Page")
        case .nextPage: return String(localized: "Next Page")
        case .firstPage: return String(localized: "First Page")
        case .lastPage: return String(localized: "Last Page")
        case .undo: return String(localized: "Undo")
        case .redo: return String(localized: "Redo")
        case .cut: return String(localized: "Cut")
        case .copy: return String(localized: "Copy")
        case .copyRowsExplicit: return String(localized: "Copy Rows")
        case .copyWithHeaders: return String(localized: "Copy with Headers")
        case .copyAsJson: return String(localized: "Copy as JSON")
        case .copyCellValue: return String(localized: "Copy Cell Value")
        case .copyAsCsv: return String(localized: "Copy as CSV")
        case .copyAsCsvWithHeaders: return String(localized: "Copy as CSV with Headers")
        case .copyAsMarkdown: return String(localized: "Copy as Markdown")
        case .copyAsInClause: return String(localized: "Copy as IN Clause")
        case .copyAsInsert: return String(localized: "Copy as INSERT Statements")
        case .copyAsUpdate: return String(localized: "Copy as UPDATE Statements")
        case .paste: return String(localized: "Paste")
        case .delete: return String(localized: "Delete")
        case .selectAll: return String(localized: "Select All")
        case .clearSelection: return String(localized: "Clear Selection")
        case .addRow: return String(localized: "Add Row")
        case .duplicateRow: return String(localized: "Duplicate Row")
        case .setValueEmpty: return String(localized: "Set Value to Empty")
        case .setValueNull: return String(localized: "Set Value to NULL")
        case .setValueDefault: return String(localized: "Set Value to Default")
        case .generateUUIDv4: return SetValueOptions.title(for: .uuid(.v4))
        case .generateUUIDv7: return SetValueOptions.title(for: .uuid(.v7))
        case .setCellsToValue: return String(localized: "Set Cells to Value")
        case .restorePreviousValues: return String(localized: "Restore Previous Values")
        case .truncateTable: return String(localized: "Truncate Table")
        case .toggleHeaderRow: return String(localized: "Switch First Row Between Header/Data")
        case .previewFKReference: return String(localized: "Preview FK Reference")
        case .openValueEditor: return String(localized: "Open Value Editor")
        case .saveAsFavorite: return String(localized: "Save as Favorite")
        case .toggleTableBrowser: return String(localized: "Toggle Table Browser")
        case .showTablesList: return String(localized: "Show Tables")
        case .showFavoritesList: return String(localized: "Show Favorites")
        case .toggleInspector: return String(localized: "Toggle Inspector")
        case .toggleAssistant: return String(localized: "Toggle Assistant")
        case .toggleAgentMode: return String(localized: "Toggle Agent Mode")
        case .newAgentSession: return String(localized: "New Session")
        case .openAgentSession: return String(localized: "Open Session")
        case .closeAgentSession: return String(localized: "Close Session")
        case .deleteAgentSession: return String(localized: "Delete Session")
        case .newAIConversation: return String(localized: "New Conversation")
        case .toggleFilters: return String(localized: "Toggle Filters")
        case .toggleHistory: return String(localized: "Toggle History")
        case .toggleResults: return String(localized: "Toggle Results")
        case .showDataView: return String(localized: "Data View")
        case .showStructureView: return String(localized: "Structure View")
        case .showJSONView: return String(localized: "JSON View")
        case .showChartView: return String(localized: "Chart View")
        case .showMapView: return String(localized: "Map View")
        case .showOutputView: return String(localized: "Output View")
        case .previousResultTab: return String(localized: "Previous Result")
        case .nextResultTab: return String(localized: "Next Result")
        case .pinResultTab: return String(localized: "Pin Result")
        case .closeResultTab: return String(localized: "Close Result Tab")
        case .focusConnections: return String(localized: "Focus Connections")
        case .focusSidebarSearch: return String(localized: "Focus Sidebar Filter")
        case .focusObjectList: return String(localized: "Focus Object List")
        case .focusEditor: return String(localized: "Focus Editor")
        case .focusResults: return String(localized: "Focus Results")
        case .focusInspector: return String(localized: "Focus Inspector")
        case .focusAssistant: return String(localized: "Focus Assistant")
        case .showPreviousTab: return String(localized: "Show Previous Tab")
        case .showNextTab: return String(localized: "Show Next Tab")
        case .switchToRecentTab: return String(localized: "Switch to Recent Tab")
        case .switchToLeastRecentTab: return String(localized: "Switch to Least Recent Tab")
        case .showPreviousWindowTab: return String(localized: "Show Previous Window Tab")
        case .showNextWindowTab: return String(localized: "Show Next Window Tab")
        case .toggleWorkspaceRail: return String(localized: "Toggle Connections")
        case .toggleTabBar: return String(localized: "Toggle Tab Bar")
        case .showPreviousWorkspace: return String(localized: "Show Previous Connection")
        case .showNextWorkspace: return String(localized: "Show Next Connection")
        case .aiReviewQuery: return String(localized: "Review with AI")
        case .aiExplainQuery: return String(localized: "Explain with AI")
        case .aiOptimizeQuery: return String(localized: "Optimize with AI")
        case .debugContinue: return String(localized: "Continue")
        case .debugStepOver: return String(localized: "Step Over")
        case .debugStepInto: return String(localized: "Step Into")
        case .debugStepOut: return String(localized: "Step Out")
        case .toggleBreakpoint: return String(localized: "Toggle Breakpoint")
        }
    }
}

struct ShortcutSection: Identifiable, Equatable {
    let category: ShortcutCategory
    let actions: [ShortcutAction]

    var id: ShortcutCategory { category }
}

extension ShortcutAction {
    private static let modifierGlyphs: Set<Character> = ["⌃", "⌥", "⇧", "⌘"]

    // Every whitespace-separated term has to match; a term holding a modifier glyph can match the bound key too.
    static func settingsSections(
        matching query: String,
        in settings: KeyboardSettings,
        enabledModules: Set<AppModule>
    ) -> [ShortcutSection] {
        let terms = query.split(whereSeparator: \.isWhitespace).map(String.init)
        return ShortcutCategory.allCases.compactMap { category in
            let actions = settingsRows(in: category, enabledModules: enabledModules)
                .filter { $0.matches(terms, in: settings) }
            return actions.isEmpty ? nil : ShortcutSection(category: category, actions: actions)
        }
    }

    private func matches(_ terms: [String], in settings: KeyboardSettings) -> Bool {
        terms.allSatisfy { term in
            if displayName.localizedStandardContains(term) || category.displayName.localizedStandardContains(term) {
                return true
            }
            guard term.contains(where: { Self.modifierGlyphs.contains($0) }),
                  let key = settings.boundKey(for: self) else { return false }
            return key.displayString.localizedStandardContains(term)
        }
    }
}

extension ShortcutAction {
    // Owned by the embedded editor and not rebindable; listed so an editor-context binding never shadows one.
    static var editorBuiltIns: [(key: BoundKey, name: String)] {
        ShortcutLayoutTables.current.editorBuiltIns
    }

    fileprivate static let editorBuiltInSpecs: [(key: BoundKey.Spec, name: String)] = [
        (.character("/", command: true), String(localized: "Toggle Comment")),
        (.character("[", command: true), String(localized: "Outdent")),
        (.character("]", command: true), String(localized: "Indent")),
        (.character("d", command: true, shift: true), String(localized: "Duplicate Line")),
        (.character("k", command: true, shift: true), String(localized: "Delete Line")),
        (.special(.space, control: true), String(localized: "Show Completions")),
        (.special(.upArrow, option: true), String(localized: "Move Line Up")),
        (.special(.downArrow, option: true), String(localized: "Move Line Down")),
        (.special(.upArrow, shift: true, option: true), String(localized: "Extend Selection to Previous Statement")),
        (.special(.downArrow, shift: true, option: true), String(localized: "Extend Selection to Next Statement"))
    ]

    // StandardKeyBinding.dict and the text input keys: they resolve last, in interpretKeyEvents, so an enabled menu equivalent always beats them.
    static let standardTextEditingBindings: [(key: BoundKey, name: String)] = [
        (.special(.delete, command: true), String(localized: "Delete to Beginning of Line")),
        (.special(.delete, option: true), String(localized: "Delete Word Backward")),
        (.special(.forwardDelete, option: true), String(localized: "Delete Word Forward")),
        (.special(.delete, shift: true), String(localized: "Delete Backward")),
        (.special(.forwardDelete, shift: true), String(localized: "Delete Forward")),
        (.special(.space, shift: true), String(localized: "Insert Space")),
        (.special(.space, option: true), String(localized: "Insert Non-Breaking Space")),
        (.special(.escape, option: true), String(localized: "Complete Word")),
        (.special(.leftArrow, command: true), String(localized: "Move to Beginning of Line")),
        (.special(.rightArrow, command: true), String(localized: "Move to End of Line")),
        (.special(.upArrow, command: true), String(localized: "Move to Beginning of Document")),
        (.special(.downArrow, command: true), String(localized: "Move to End of Document")),
        (.special(.leftArrow, option: true), String(localized: "Move Word Left")),
        (.special(.rightArrow, option: true), String(localized: "Move Word Right"))
    ]

    // Hardcoded by a menu builder: AppKit blanks the loser when two items share a combo, so no action may take one. A new menu-builder key goes here too.
    static var reservedAppShortcuts: [(key: BoundKey, name: String)] {
        ShortcutLayoutTables.current.reserved
    }

    fileprivate static let reservedAppShortcutSpecs: [(key: BoundKey.Spec, name: String)] = {
        var shortcuts: [(key: BoundKey.Spec, name: String)] = [
            (.character("=", command: true), String(localized: "Zoom In")),
            (.character("-", command: true), String(localized: "Zoom Out")),
            (.character(",", command: true), String(localized: "Settings…")),
            (.character("h", command: true), String(localized: "Hide TablePro")),
            (.character("h", command: true, option: true), String(localized: "Hide Others")),
            (.character("q", command: true), String(localized: "Quit TablePro")),
            (.character("m", command: true), String(localized: "Minimize")),
            (.character("t", command: true, option: true), String(localized: "Show Toolbar")),
            (.character("f", command: true, control: true), String(localized: "Enter Full Screen")),
            // The inspector's own keys: a menu item bound to either would take it first, even while disabled.
            (.character("n", option: true, control: true), String(localized: "Set NULL")),
            (.character("d", option: true, control: true), String(localized: "Set DEFAULT"))
        ]
        for number in 1...9 {
            shortcuts.append((
                .character(Character(String(number)), command: true),
                String(format: String(localized: "Select Tab %d"), number)
            ))
        }
        return shortcuts
    }()

    static func reservedConflict(for key: BoundKey, context: ShortcutContext) -> String? {
        if let appName = reservedAppShortcuts.first(where: { $0.key == key })?.name {
            return appName
        }
        guard context == .editor || context == .global else { return nil }
        if let editorName = editorBuiltIns.first(where: { $0.key == key })?.name {
            return editorName
        }
        return standardTextEditingBindings.first(where: { $0.key == key })?.name
    }

    // Only grid actions stand down while text has focus; an editor or global action keeps its key and the recorder refuses the combo instead.
    func shadowsStandardTextEditingBinding(_ key: BoundKey?) -> Bool {
        guard context == .dataGrid, let key, !key.isCleared else { return false }
        return Self.standardTextEditingBindings.contains { $0.key == key }
    }
}

// Only overrides are stored, keyed by action rawValue; a renamed action's stale entry never matches.
struct KeyboardSettings: Codable, Equatable {
    var shortcuts: [String: BoundKey]

    static let `default` = KeyboardSettings(shortcuts: [:])

    init(shortcuts: [String: BoundKey] = [:]) {
        self.shortcuts = shortcuts
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        // The two shapes never decode each other (keyCode vs key); entries drop one by one only after both fail, or a legacy file would lose them all.
        if let modern = try? container.decodeIfPresent([String: BoundKey].self, forKey: .shortcuts) {
            shortcuts = modern
        } else if let legacy = try? container.decode([String: LegacyKeyCombo].self, forKey: .shortcuts) {
            shortcuts = legacy.compactMapValues { $0.migrated() }
        } else {
            shortcuts = container.decodeSettingEntries(.shortcuts)
        }
    }

    // A default an override claims yields here, never in `shortcuts`, so rebinding the claimant re-arms it and the action never reads as customized.
    func shortcut(for action: ShortcutAction) -> BoundKey? {
        if let override = shortcuts[action.rawValue] {
            return override
        }
        guard let fallback = Self.defaultShortcuts[action] else { return nil }
        guard findOverrideClaimant(of: fallback, excluding: action) == nil else { return nil }
        return fallback
    }

    // Only overrides claim: DefaultShortcutHygieneTests keeps two defaults from colliding.
    private func findOverrideClaimant(of key: BoundKey, excluding action: ShortcutAction) -> ShortcutAction? {
        guard !key.isCleared else { return nil }
        for (rawValue, override) in shortcuts {
            guard let other = ShortcutAction(rawValue: rawValue), other != action, !override.isCleared else {
                continue
            }
            guard override == key, other.contends(with: action) else { continue }
            if let module = other.module, !AppModule.storedEnabledModules().contains(module) {
                continue
            }
            return other
        }
        return nil
    }

    func boundKey(for action: ShortcutAction) -> BoundKey? {
        guard let key = shortcut(for: action), !key.isCleared else { return nil }
        return key
    }

    func isCustomized(_ action: ShortcutAction) -> Bool {
        shortcuts[action.rawValue] != nil
    }

    var customizedCount: Int {
        shortcuts.keys.filter { ShortcutAction(rawValue: $0) != nil }.count
    }

    func defaultClaimant(for action: ShortcutAction) -> ShortcutAction? {
        guard !isCustomized(action), let fallback = Self.defaultShortcuts[action] else { return nil }
        return findOverrideClaimant(of: fallback, excluding: action)
    }

    func findConflict(for key: BoundKey, excluding action: ShortcutAction) -> ShortcutAction? {
        findConflict(for: key, excluding: action, enabledModules: AppModule.storedEnabledModules())
    }

    func findConflict(
        for key: BoundKey,
        excluding action: ShortcutAction,
        enabledModules: Set<AppModule>
    ) -> ShortcutAction? {
        conflicts(for: key, excluding: action, enabledModules: enabledModules).first
    }

    func conflicts(
        for key: BoundKey,
        excluding action: ShortcutAction,
        enabledModules: Set<AppModule>
    ) -> [ShortcutAction] {
        guard !key.isCleared else { return [] }
        return ShortcutAction.allCases.filter { other in
            other != action
                && other.isAvailable(enabledModules: enabledModules)
                && action.contends(with: other)
                && boundKey(for: other) == key
        }
    }

    mutating func setShortcut(_ key: BoundKey, for action: ShortcutAction) {
        shortcuts[action.rawValue] = key
    }

    mutating func clearShortcut(for action: ShortcutAction) {
        shortcuts[action.rawValue] = BoundKey.cleared
    }

    mutating func resetToDefault(for action: ShortcutAction) {
        shortcuts.removeValue(forKey: action.rawValue)
    }

    // Picking the default again stores nothing, so the action stops reading as customized.
    func assigning(_ key: BoundKey, to action: ShortcutAction) -> KeyboardSettings {
        var next = self
        if key == Self.defaultShortcuts[action], findOverrideClaimant(of: key, excluding: action) == nil {
            next.resetToDefault(for: action)
        } else {
            next.setShortcut(key, for: action)
        }
        return next
    }

    // An action with no default needs no cleared marker to have no key.
    func clearing(_ action: ShortcutAction) -> KeyboardSettings {
        var next = self
        if Self.defaultShortcuts[action] == nil {
            next.resetToDefault(for: action)
        } else {
            next.clearShortcut(for: action)
        }
        return next
    }

    func resetting(_ action: ShortcutAction) -> KeyboardSettings {
        var next = self
        next.resetToDefault(for: action)
        return next
    }

    // A holder still on its default needs no write: the new override claims that default.
    func reassigning(
        _ key: BoundKey,
        to action: ShortcutAction,
        enabledModules: Set<AppModule>
    ) -> KeyboardSettings {
        var next = self
        for holder in conflicts(for: key, excluding: action, enabledModules: enabledModules) where isCustomized(holder) {
            next = next.clearing(holder)
        }
        return next.assigning(key, to: action)
    }

    // Drops overrides that can never dispatch (a bare key on a menu action); cleared and unknown entries stay.
    func sanitized() -> KeyboardSettings {
        var cleaned = shortcuts
        for (rawValue, key) in shortcuts {
            guard let action = ShortcutAction(rawValue: rawValue), !key.isCleared else { continue }
            if !key.hasModifier, !action.allowsBareKey, !key.isFunctionKey {
                cleaned.removeValue(forKey: rawValue)
            }
        }
        return KeyboardSettings(shortcuts: cleaned)
    }

    // A bare key reaches the focused responder, never a menu key equivalent.
    func keyboardShortcut(for action: ShortcutAction) -> KeyboardShortcut? {
        guard !action.isReadByFocusedGrid,
              let key = shortcut(for: action), !key.isCleared, key.hasModifier || key.isFunctionKey,
              let equivalent = key.swiftUIKeyEquivalent else {
            return nil
        }
        return KeyboardShortcut(equivalent, modifiers: key.eventModifiers)
    }

    func menuKeyEquivalent(for action: ShortcutAction) -> (characters: String, modifiers: NSEvent.ModifierFlags)? {
        guard !action.isReadByFocusedGrid,
              let key = shortcut(for: action), !key.isCleared, key.hasModifier || key.isFunctionKey,
              let characters = key.menuKeyEquivalent else {
            return nil
        }
        return (characters, key.modifierFlags)
    }

    func shortcutHint(_ label: String, for action: ShortcutAction) -> String {
        guard let key = shortcut(for: action), !key.isCleared else { return label }
        return "\(label) (\(key.displayString))"
    }

    static var defaultShortcuts: [ShortcutAction: BoundKey] {
        ShortcutLayoutTables.current.defaults
    }

    // Commit and Roll Back Transaction ship unbound: they are infrequent, and a stray Roll Back discards work.
    fileprivate static let defaultShortcutSpecs: [ShortcutAction: BoundKey.Spec] = [
        // Connections
        .newConnection: .character("n", command: true),
        .openDatabase: .character("k", command: true),
        .switchConnection: .character("c", command: true, control: true),
        .moveTabToConnection: .character("c", command: true, option: true, control: true),
        .showServerDashboard: .character("d", command: true, shift: true, option: true),
        .showQueryInsights: .character("i", command: true, shift: true, option: true),

        // Editor & Query
        .openFile: .character("o", command: true),
        .saveChanges: .character("s", command: true),
        .saveAs: .character("s", command: true, shift: true),
        // Not Finder's Option-Command-C, which is Copy with Headers. Copy Relative Path has no default.
        .copyPath: .character("c", command: true, shift: true, option: true),
        .executeQuery: .special(.return, command: true),
        .executeAllStatements: .special(.return, command: true, shift: true),
        .executeQueryWithoutLimit: .special(.return, command: true, option: true),
        .cancelQuery: .character(".", command: true),
        .explainQuery: .character("e", command: true, option: true),
        .formatQuery: .character("l", command: true, shift: true),
        .previousStatement: .special(.leftArrow, command: true, control: true),
        .nextStatement: .special(.rightArrow, command: true, control: true),
        .runStatementAndAdvance: .special(.return, command: true, control: true),
        .foldAll: .special(.leftArrow, command: true, shift: true, option: true),
        .unfoldAll: .special(.rightArrow, command: true, shift: true, option: true),
        .toggleFold: .special(.leftArrow, command: true, option: true),
        .previewSQL: .character("p", command: true, shift: true),
        .find: .character("f", command: true),
        .findAndReplace: .character("f", command: true, option: true),
        .findNext: .character("g", command: true),
        .findPrevious: .character("g", command: true, shift: true),
        .useSelectionForFind: .character("e", command: true),
        .aiReviewQuery: .character("l", command: true, shift: true, option: true),
        .aiExplainQuery: .character("l", command: true),
        .aiOptimizeQuery: .character("l", command: true, option: true),
        .export: .character("e", command: true, shift: true),
        .exportResults: .character("e", command: true, shift: true, option: true),
        .importData: .character("i", command: true, shift: true),

        // Data Grid
        .undo: .character("z", command: true),
        .redo: .character("z", command: true, shift: true),
        .cut: .character("x", command: true),
        .copy: .character("c", command: true),
        .copyRowsExplicit: .character("c", command: true, shift: true),
        .copyWithHeaders: .character("c", command: true, option: true),
        .copyAsJson: .character("j", command: true, option: true),
        .paste: .character("v", command: true),
        .delete: .special(.delete, command: true),
        .selectAll: .character("a", command: true),
        .addRow: .character("n", command: true, shift: true),
        .duplicateRow: .character("d", command: true, shift: true),
        .truncateTable: .special(.delete, option: true),
        .toggleHeaderRow: .character("h", command: true, shift: true),
        .previewFKReference: .special(.space),
        .openValueEditor: .special(.return, option: true),
        .saveAsFavorite: .character("d", command: true),
        .previousPage: .character("[", command: true),
        .nextPage: .character("]", command: true),
        .firstPage: .special(.upArrow, command: true, option: true),
        .lastPage: .special(.downArrow, command: true, option: true),
        .refresh: .character("r", command: true),
        .jumpToColumn: .character("j", command: true, shift: true),

        // Navigation
        // Not Safari's chord: Cmd-[ ] page and indent, Opt-Cmd-[ ] step results, Shift-Cmd-[ ] step tabs, and two menu items cannot share one.
        .navigateBack: .character("[", command: true, control: true),
        .navigateForward: .character("]", command: true, control: true),
        .newTab: .character("t", command: true),
        .closeTab: .character("w", command: true),
        .reopenClosedTab: .character("t", command: true, shift: true),
        .quickSwitcher: .character("o", command: true, shift: true),
        .toggleTableBrowser: .character("0", command: true),
        .toggleInspector: .character("i", command: true, option: true),
        .toggleAssistant: .character("a", command: true, option: true),
        // Not Shift-Cmd-A, Apple's Deselect All, which clearSelection waits for.
        .toggleAgentMode: .character("a", command: true, shift: true, option: true),
        .toggleFilters: .character("f", command: true, shift: true),
        .toggleHistory: .character("y", command: true),
        .toggleResults: .character("r", command: true, option: true),
        // Xcode's inspector-pane pattern; Command-1 to 9 stay with the window's tabs.
        .showDataView: .character("1", command: true, option: true),
        .showStructureView: .character("2", command: true, option: true),
        .showJSONView: .character("3", command: true, option: true),
        .showChartView: .character("4", command: true, option: true),
        .showMapView: .character("5", command: true, option: true),
        .showOutputView: .character("6", command: true, option: true),
        .previousResultTab: .character("[", command: true, option: true),
        .nextResultTab: .character("]", command: true, option: true),
        .pinResultTab: .character("p", command: true, option: true),
        .closeResultTab: .character("w", command: true, shift: true),
        // Control added to Show Connections, as Focus Inspector adds it to Show Inspector.
        .focusConnections: .character("0", command: true, option: true, control: true),
        .focusSidebarSearch: .character("f", command: true, option: true, control: true),
        .focusObjectList: .character("l", command: true, option: true, control: true),
        .focusEditor: .character("e", command: true, option: true, control: true),
        .focusResults: .character("r", command: true, option: true, control: true),
        .focusInspector: .character("i", command: true, option: true, control: true),
        .focusAssistant: .character("a", command: true, option: true, control: true),
        .showPreviousTab: .character("[", command: true, shift: true),
        .showNextTab: .character("]", command: true, shift: true),
        // Control-Tab is AppKit's own tab-switching chord, not a system hotkey; window tabs get no default so they never take it.
        .switchToRecentTab: .special(.tab, control: true),
        .switchToLeastRecentTab: .special(.tab, shift: true, control: true),
        .toggleWorkspaceRail: .character("0", command: true, option: true),
        .showPreviousWorkspace: .special(.upArrow, command: true, control: true),
        .showNextWorkspace: .special(.downArrow, command: true, control: true),

        // Xcode's keys. Toggle Breakpoint ships unbound: current macOS lists Command-Backslash as a system hotkey, which the recorder refuses.
        .debugContinue: .character("y", command: true, control: true),
        .debugStepOver: .special(.f6),
        .debugStepInto: .special(.f7),
        .debugStepOut: .special(.f8)
    ]
}

// A default names a character, and the key that types it moves with the layout: a table built for US turns Undo into ⌘Y on German.
struct ShortcutLayoutTables: Sendable {
    let layoutID: String
    let defaults: [ShortcutAction: BoundKey]
    let reserved: [(key: BoundKey, name: String)]
    let editorBuiltIns: [(key: BoundKey, name: String)]

    init(layout: KeyboardLayout.Snapshot) {
        layoutID = layout.id
        defaults = KeyboardSettings.defaultShortcutSpecs.mapValues { $0.resolved(on: layout) }
        reserved = ShortcutAction.reservedAppShortcutSpecs.map { (key: $0.key.resolved(on: layout), name: $0.name) }
        editorBuiltIns = ShortcutAction.editorBuiltInSpecs.map { (key: $0.key.resolved(on: layout), name: $0.name) }
    }

    private static let cache = OSAllocatedUnfairLock<ShortcutLayoutTables?>(initialState: nil)

    static var current: ShortcutLayoutTables {
        let layoutID = KeyboardLayout.currentID
        if let cached = cache.withLock({ $0 }), cached.layoutID == layoutID {
            return cached
        }
        let built = ShortcutLayoutTables(layout: KeyboardLayout.current)
        cache.withLock { $0 = built }
        return built
    }
}

// The pre-keyCode stored shape, read only to migrate.
private struct LegacyKeyCombo: Codable {
    let key: String
    var command = false
    var shift = false
    var option = false
    var control = false
    var isSpecialKey = false

    func migrated() -> BoundKey? {
        BoundKey(
            legacyKey: key,
            isSpecialKey: isSpecialKey,
            command: command,
            shift: shift,
            option: option,
            control: control
        )
    }
}
