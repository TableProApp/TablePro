import AppKit
import os
import SwiftUI

enum ShortcutAction: String, Codable, CaseIterable, Identifiable {
    // Connections
    case manageConnections
    case showWelcome
    case newConnection
    case openDatabase
    case switchConnection
    case moveTabToConnection
    case disconnect
    case closeConnection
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
    case fetchAllRows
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
    case toggleQueryParameters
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
    case countRowsExactly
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
    case keepTabOpen
    case quickSwitcher
    case toggleTableBrowser
    case showObjectsNavigator
    case showQueriesNavigator
    case showHistoryNavigator
    case showSearchNavigator
    case toggleInspector
    case toggleAssistant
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

    // Terminal, listed only while the Terminal module is on
    case newTerminalTab
    case clearTerminal
    case selectTerminalCommandOutput
    case previousTerminalPrompt
    case nextTerminalPrompt

    var id: String { rawValue }

    var command: Command {
        CommandRegistry.command(for: self)
    }

    var category: ShortcutCategory {
        command.category
    }

    var module: AppModule? {
        command.module
    }

    // An action of a module that is off has no row, no menu item and no say in a conflict.
    func isAvailable(enabledModules: Set<AppModule>) -> Bool {
        module.map { enabledModules.contains($0) } ?? true
    }

    static func settingsRows(in category: ShortcutCategory, enabledModules: Set<AppModule>) -> [ShortcutAction] {
        allCases.filter { $0.category == category && $0.isAvailable(enabledModules: enabledModules) }
    }

    var context: ShortcutContext {
        command.context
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

    // The menu bar and Settings > Keyboard read this one name.
    var displayName: String {
        command.title
    }

    var menuTitle: String {
        command.menuTitle ?? command.title
    }
}

struct ShortcutSection: Identifiable, Equatable {
    let category: ShortcutCategory
    let actions: [ShortcutAction]

    var id: ShortcutCategory { category }
}

// Which shortcuts the Keyboard pane lists: every one, or only those changed from their default.
enum ShortcutListScope: String, CaseIterable, Identifiable {
    case all
    case customized

    var id: String { rawValue }

    var title: String {
        switch self {
        case .all: String(localized: "All")
        case .customized: String(localized: "Customized")
        }
    }
}

extension ShortcutAction {
    private static let modifierGlyphs: Set<Character> = ["⌃", "⌥", "⇧", "⌘"]

    // Every whitespace-separated term has to match; a term holding a modifier glyph can match the bound key too.
    static func settingsSections(
        matching query: String,
        in settings: KeyboardSettings,
        enabledModules: Set<AppModule>,
        scope: ShortcutListScope = .all
    ) -> [ShortcutSection] {
        let terms = query.split(whereSeparator: \.isWhitespace).map(String.init)
        return ShortcutCategory.allCases.compactMap { category in
            let actions = settingsRows(in: category, enabledModules: enabledModules)
                .filter { scope == .all || settings.isCustomized($0) }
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
    static var editorBuiltIns: [(key: BoundKey, name: String)] {
        ShortcutLayoutTables.current.editorBuiltIns
    }

    static var standardTextEditingBindings: [(key: BoundKey, name: String)] {
        CommandRegistry.standardTextEditingBindings
    }

    static var reservedAppShortcuts: [(key: BoundKey, name: String)] {
        ShortcutLayoutTables.current.reserved
    }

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
}

// A default names a character, and the key that types it moves with the layout: a table built for US turns Undo into ⌘Y on German.
struct ShortcutLayoutTables: Sendable {
    let layoutID: String
    let defaults: [ShortcutAction: BoundKey]
    let reserved: [(key: BoundKey, name: String)]
    let editorBuiltIns: [(key: BoundKey, name: String)]

    init(layout: KeyboardLayout.Snapshot) {
        layoutID = layout.id
        defaults = CommandRegistry.defaultKeys.mapValues { $0.resolved(on: layout) }
        reserved = CommandRegistry.ownedKeys.map { (key: $0.key.resolved(on: layout), name: $0.name) }
        editorBuiltIns = CommandRegistry.editorBuiltIns.map { (key: $0.key.resolved(on: layout), name: $0.name) }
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
