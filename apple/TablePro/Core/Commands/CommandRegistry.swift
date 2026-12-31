import AppKit

// The focused responder resolves a combo (Cmd-[ pages the grid and outdents the editor), so two actions conflict only when their contexts can be active at once.
enum ShortcutContext: String, Sendable {
    case global
    case editor
    case dataGrid

    // Editor and grid may share a combo: the editor's local key monitor takes it while the editor has focus.
    func overlaps(_ other: ShortcutContext) -> Bool {
        self == .global || other == .global || self == other
    }
}

enum ShortcutCategory: String, Codable, CaseIterable, Identifiable, Sendable {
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

// A rebindable command. `title` names it in the menu bar and in Settings > Keyboard; `menuTitle` only where the submenu around the item says what the short form drops.
struct Command: Sendable {
    let action: ShortcutAction
    let title: String
    let menuTitle: String?
    let category: ShortcutCategory
    let context: ShortcutContext
    let defaultKey: BoundKey.Spec?
    let module: AppModule?

    var id: String { action.rawValue }

    fileprivate init(
        _ action: ShortcutAction,
        _ title: String,
        _ category: ShortcutCategory,
        context: ShortcutContext = .global,
        key: BoundKey.Spec? = nil,
        menuTitle: String? = nil,
        module: AppModule? = nil
    ) {
        self.action = action
        self.title = title
        self.menuTitle = menuTitle
        self.category = category
        self.context = context
        self.defaultKey = key
        self.module = module
    }
}

// A command whose key the app fixes; no setting moves it, so the recorder refuses its key for any other command.
enum FixedCommand: String, CaseIterable, Sendable {
    case settings
    case hideApp
    case hideOthers
    case quit
    case minimize
    case zoomIn
    case zoomOut
    case showToolbar
    case enterFullScreen
    case selectTab1
    case selectTab2
    case selectTab3
    case selectTab4
    case selectTab5
    case selectTab6
    case selectTab7
    case selectTab8
    case selectLastTab

    static let numberedTabs: [FixedCommand] = [
        .selectTab1, .selectTab2, .selectTab3, .selectTab4, .selectTab5, .selectTab6, .selectTab7, .selectTab8,
    ]

    var id: String { rawValue }

    var title: String {
        switch self {
        case .settings: return String(localized: "Settings…")
        case .hideApp: return String(localized: "Hide TablePro")
        case .hideOthers: return String(localized: "Hide Others")
        case .quit: return String(localized: "Quit TablePro")
        case .minimize: return String(localized: "Minimize")
        case .zoomIn: return String(localized: "Zoom In")
        case .zoomOut: return String(localized: "Zoom Out")
        case .showToolbar: return String(localized: "Show Toolbar")
        case .enterFullScreen: return String(localized: "Enter Full Screen")
        case .selectLastTab: return String(localized: "Select Last Tab")
        default: return String(format: String(localized: "Select Tab %d"), tabNumber ?? 0)
        }
    }

    // 1 to 8; Command-9 selects the last tab, as Safari does.
    var tabNumber: Int? {
        Self.numberedTabs.firstIndex(of: self).map { $0 + 1 }
    }

    var keyEquivalent: String {
        switch self {
        case .settings: return ","
        case .hideApp, .hideOthers: return "h"
        case .quit: return "q"
        case .minimize: return "m"
        case .zoomIn: return "="
        case .zoomOut: return "-"
        case .showToolbar: return "t"
        case .enterFullScreen: return "f"
        case .selectLastTab: return "9"
        default: return tabNumber.map(String.init) ?? ""
        }
    }

    var modifiers: NSEvent.ModifierFlags {
        switch self {
        case .hideOthers, .showToolbar: return [.command, .option]
        case .enterFullScreen: return [.command, .control]
        default: return .command
        }
    }

    var key: BoundKey.Spec {
        .character(
            Character(keyEquivalent),
            command: modifiers.contains(.command),
            shift: modifiers.contains(.shift),
            option: modifiers.contains(.option),
            control: modifiers.contains(.control)
        )
    }
}

enum CommandRegistry {
    static let commands: [Command] = ShortcutAction.allCases.map(entry)

    private static let byAction: [ShortcutAction: Command] = Dictionary(
        commands.map { ($0.action, $0) },
        uniquingKeysWith: { first, _ in first }
    )

    static func command(for action: ShortcutAction) -> Command {
        byAction[action] ?? entry(action)
    }

    static var ids: [String] {
        commands.map(\.id) + FixedCommand.allCases.map(\.id)
    }

    static var defaultKeys: [ShortcutAction: BoundKey.Spec] {
        commands.reduce(into: [:]) { keys, command in
            keys[command.action] = command.defaultKey
        }
    }

    // Keys an app menu item or a view owns. AppKit blanks the loser when two items share a combo, so no command may take one.
    static var ownedKeys: [(key: BoundKey.Spec, name: String)] {
        FixedCommand.allCases.map { (key: $0.key, name: $0.title) } + viewOwnedKeys
    }

    // The inspector's own keys: a menu item bound to either would take it first, even while disabled.
    private static let viewOwnedKeys: [(key: BoundKey.Spec, name: String)] = [
        (.character("n", option: true, control: true), String(localized: "Set NULL")),
        (.character("d", option: true, control: true), String(localized: "Set DEFAULT")),
    ]

    // The sidebar navigators' keys, Objects to Search, as Xcode gives its navigators Command-1 to 9.
    static let navigatorKeys: [BoundKey.Spec] = (1...4).map { number in
        .character(Character(String(number)), command: true, control: true)
    }

    // Owned by the embedded editor and not rebindable; listed so an editor-context binding never shadows one.
    static let editorBuiltIns: [(key: BoundKey.Spec, name: String)] = [
        (.character("/", command: true), String(localized: "Toggle Comment")),
        (.character("[", command: true), String(localized: "Outdent")),
        (.character("]", command: true), String(localized: "Indent")),
        (.character("d", command: true, shift: true), String(localized: "Duplicate Line")),
        (.character("k", command: true, shift: true), String(localized: "Delete Line")),
        (.special(.space, control: true), String(localized: "Show Completions")),
        (.special(.upArrow, option: true), String(localized: "Move Line Up")),
        (.special(.downArrow, option: true), String(localized: "Move Line Down")),
        (.special(.upArrow, shift: true, option: true), String(localized: "Extend Selection to Previous Statement")),
        (.special(.downArrow, shift: true, option: true), String(localized: "Extend Selection to Next Statement")),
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
        (.special(.rightArrow, option: true), String(localized: "Move Word Right")),
    ]

    // Commit and Roll Back Transaction ship unbound: they are infrequent, and a stray Roll Back discards work.
    // swiftlint:disable:next function_body_length
    private static func entry(_ action: ShortcutAction) -> Command {
        switch action {
        case .manageConnections:
            Command(action, String(localized: "Manage Connections"), .connections)
        // Xcode binds Welcome to Xcode to Shift-Command-1.
        case .showWelcome:
            Command(
                action, String(localized: "Welcome to TablePro"), .connections,
                key: .character("1", command: true, shift: true)
            )
        case .newConnection:
            Command(action, String(localized: "New Connection…"), .connections, key: .character("n", command: true))
        case .openDatabase:
            Command(action, String(localized: "Switch Database…"), .connections, key: .character("k", command: true))
        case .switchConnection:
            Command(
                action, String(localized: "Switch Connection…"), .connections,
                key: .character("c", command: true, control: true)
            )
        case .moveTabToConnection:
            Command(
                action, String(localized: "Move Tab to Connection…"), .connections,
                key: .character("c", command: true, option: true, control: true)
            )
        // Command-Period stops a query; Option widens it to the session.
        case .disconnect:
            Command(
                action, String(localized: "Disconnect"), .connections,
                key: .character(".", command: true, option: true)
            )
        // Not Option-Command-W, which macOS gives to Close All.
        case .closeConnection:
            Command(
                action, String(localized: "Close Connection"), .connections,
                key: .character("w", command: true, control: true)
            )
        case .showServerDashboard:
            Command(
                action, String(localized: "Server Dashboard"), .connections,
                key: .character("d", command: true, shift: true, option: true)
            )
        case .showQueryInsights:
            Command(
                action, String(localized: "Query Insights"), .connections,
                key: .character("i", command: true, shift: true, option: true)
            )
        case .commitTransaction:
            Command(action, String(localized: "Commit Transaction"), .connections)
        case .rollbackTransaction:
            Command(action, String(localized: "Roll Back Transaction"), .connections)

        case .openFile:
            Command(action, String(localized: "Open File…"), .editor, key: .character("o", command: true))
        case .saveChanges:
            Command(action, String(localized: "Save"), .editor, key: .character("s", command: true))
        case .saveAs:
            Command(action, String(localized: "Save As…"), .editor, key: .character("s", command: true, shift: true))
        // Not Finder's Option-Command-C, which is Copy with Headers.
        case .copyPath:
            Command(
                action, String(localized: "Copy Path"), .editor,
                key: .character("c", command: true, shift: true, option: true)
            )
        case .copyRelativePath:
            Command(action, String(localized: "Copy Relative Path"), .editor)
        case .executeQuery:
            Command(action, String(localized: "Run"), .editor, context: .editor, key: .special(.return, command: true))
        case .executeAllStatements:
            Command(
                action, String(localized: "Run All"), .editor, context: .editor,
                key: .special(.return, command: true, shift: true)
            )
        case .executeQueryWithoutLimit:
            Command(
                action, String(localized: "Run Without Limit"), .editor, context: .editor,
                key: .special(.return, command: true, option: true)
            )
        case .fetchAllRows:
            Command(action, String(localized: "Fetch All Rows"), .editor)
        case .cancelQuery:
            Command(action, String(localized: "Stop"), .editor, context: .editor, key: .character(".", command: true))
        case .explainQuery:
            Command(
                action, String(localized: "Explain Query"), .editor, context: .editor,
                key: .character("e", command: true, option: true)
            )
        case .formatQuery:
            Command(
                action, String(localized: "Format Query"), .editor, context: .editor,
                key: .character("l", command: true, shift: true)
            )
        case .removeInvisibleCharacters:
            Command(action, String(localized: "Remove Invisible Characters"), .editor, context: .editor)
        case .foldAll:
            Command(
                action, String(localized: "Fold All"), .editor, context: .editor,
                key: .special(.leftArrow, command: true, shift: true, option: true)
            )
        case .unfoldAll:
            Command(
                action, String(localized: "Unfold All"), .editor, context: .editor,
                key: .special(.rightArrow, command: true, shift: true, option: true)
            )
        case .toggleFold:
            Command(
                action, String(localized: "Toggle Fold"), .editor, context: .editor,
                key: .special(.leftArrow, command: true, option: true)
            )
        case .previousStatement:
            Command(
                action, String(localized: "Previous Statement"), .editor, context: .editor,
                key: .special(.leftArrow, command: true, control: true)
            )
        case .nextStatement:
            Command(
                action, String(localized: "Next Statement"), .editor, context: .editor,
                key: .special(.rightArrow, command: true, control: true)
            )
        case .runStatementAndAdvance:
            Command(
                action, String(localized: "Run and Advance"), .editor, context: .editor,
                key: .special(.return, command: true, control: true)
            )
        case .previewSQL:
            Command(
                action, String(localized: "Review Changes"), .editor, context: .editor,
                key: .character("p", command: true, shift: true)
            )
        case .toggleQueryParameters:
            Command(action, String(localized: "Show Parameters"), .editor, context: .editor)
        // A command that dispatches to whichever surface has focus is .global, or AppKit blanks one of the two menu items that end up sharing its combo.
        case .find:
            Command(action, String(localized: "Find…"), .editor, key: .character("f", command: true))
        case .findAndReplace:
            Command(
                action, String(localized: "Find and Replace…"), .editor,
                key: .character("f", command: true, option: true)
            )
        case .findNext:
            Command(action, String(localized: "Find Next"), .editor, key: .character("g", command: true))
        case .findPrevious:
            Command(action, String(localized: "Find Previous"), .editor, key: .character("g", command: true, shift: true))
        case .useSelectionForFind:
            Command(action, String(localized: "Use Selection for Find"), .editor, key: .character("e", command: true))
        case .aiReviewQuery:
            Command(
                action, String(localized: "Review with AI"), .editor, context: .editor,
                key: .character("l", command: true, shift: true, option: true)
            )
        case .aiExplainQuery:
            Command(
                action, String(localized: "Explain with AI"), .editor, context: .editor,
                key: .character("l", command: true)
            )
        case .aiOptimizeQuery:
            Command(
                action, String(localized: "Optimize with AI"), .editor, context: .editor,
                key: .character("l", command: true, option: true)
            )

        case .undo:
            Command(action, String(localized: "Undo"), .dataGrid, key: .character("z", command: true))
        case .redo:
            Command(action, String(localized: "Redo"), .dataGrid, key: .character("z", command: true, shift: true))
        case .cut:
            Command(action, String(localized: "Cut"), .dataGrid, key: .character("x", command: true))
        case .copy:
            Command(action, String(localized: "Copy"), .dataGrid, key: .character("c", command: true))
        case .copyCellValue:
            Command(action, String(localized: "Copy Cell Value"), .dataGrid, context: .dataGrid)
        case .copyRowsExplicit:
            Command(
                action, String(localized: "Copy Rows"), .dataGrid, context: .dataGrid,
                key: .character("c", command: true, shift: true)
            )
        case .copyWithHeaders:
            Command(
                action, String(localized: "Copy with Headers"), .dataGrid, context: .dataGrid,
                key: .character("c", command: true, option: true)
            )
        case .copyAsJson:
            Command(
                action, String(localized: "Copy as JSON"), .dataGrid, context: .dataGrid,
                key: .character("j", command: true, option: true)
            )
        case .copyAsCsv:
            Command(action, String(localized: "Copy as CSV"), .dataGrid, context: .dataGrid)
        case .copyAsCsvWithHeaders:
            Command(action, String(localized: "Copy as CSV with Headers"), .dataGrid, context: .dataGrid)
        case .copyAsMarkdown:
            Command(action, String(localized: "Copy as Markdown"), .dataGrid, context: .dataGrid)
        case .copyAsInClause:
            Command(action, String(localized: "Copy as IN Clause"), .dataGrid, context: .dataGrid)
        case .copyAsInsert:
            Command(action, String(localized: "Copy as INSERT Statements"), .dataGrid, context: .dataGrid)
        case .copyAsUpdate:
            Command(action, String(localized: "Copy as UPDATE Statements"), .dataGrid, context: .dataGrid)
        case .paste:
            Command(action, String(localized: "Paste"), .dataGrid, key: .character("v", command: true))
        case .delete:
            Command(action, String(localized: "Delete"), .dataGrid, context: .dataGrid, key: .special(.delete, command: true))
        case .selectAll:
            Command(action, String(localized: "Select All"), .dataGrid, key: .character("a", command: true))
        case .clearSelection:
            Command(action, String(localized: "Clear Selection"), .dataGrid)
        case .addRow:
            Command(
                action, String(localized: "Add Row"), .dataGrid, context: .dataGrid,
                key: .character("n", command: true, shift: true)
            )
        case .duplicateRow:
            Command(
                action, String(localized: "Duplicate Row"), .dataGrid, context: .dataGrid,
                key: .character("d", command: true, shift: true)
            )
        case .setValueEmpty:
            Command(
                action, String(localized: "Set Value to Empty"), .dataGrid, context: .dataGrid,
                menuTitle: SetValueOptions.title(for: .empty)
            )
        case .setValueNull:
            Command(
                action, String(localized: "Set Value to NULL"), .dataGrid, context: .dataGrid,
                key: .character("n", command: true, option: true),
                menuTitle: SetValueOptions.title(for: .null)
            )
        case .setValueDefault:
            Command(
                action, String(localized: "Set Value to Default"), .dataGrid, context: .dataGrid,
                menuTitle: SetValueOptions.title(for: .defaultValue)
            )
        case .generateUUIDv4:
            Command(action, SetValueOptions.title(for: .uuid(.v4)), .dataGrid, context: .dataGrid)
        case .generateUUIDv7:
            Command(action, SetValueOptions.title(for: .uuid(.v7)), .dataGrid, context: .dataGrid)
        case .setCellsToValue:
            Command(action, String(localized: "Set Cells to Value…"), .dataGrid, context: .dataGrid)
        // Named so it never falls to .global, which would let the recorder call a grid combo free for it.
        case .restorePreviousValues:
            Command(action, String(localized: "Restore Previous Values…"), .dataGrid, context: .dataGrid)
        case .truncateTable:
            Command(
                action, String(localized: "Delete All Rows…"), .dataGrid, context: .dataGrid,
                key: .special(.delete, option: true)
            )
        case .toggleHeaderRow:
            Command(
                action, String(localized: "Switch First Row Between Header and Data"), .dataGrid,
                key: .character("h", command: true, shift: true)
            )
        case .previewFKReference:
            Command(action, String(localized: "Preview Referenced Row"), .dataGrid, context: .dataGrid, key: .special(.space))
        case .openValueEditor:
            Command(
                action, String(localized: "Edit Value"), .dataGrid, context: .dataGrid,
                key: .special(.return, option: true)
            )
        case .saveAsFavorite:
            Command(
                action, String(localized: "Save Query…"), .dataGrid, context: .dataGrid,
                key: .character("d", command: true)
            )
        case .previousPage:
            Command(
                action, String(localized: "Previous Page"), .dataGrid, context: .dataGrid,
                key: .character("[", command: true)
            )
        case .nextPage:
            Command(
                action, String(localized: "Next Page"), .dataGrid, context: .dataGrid,
                key: .character("]", command: true)
            )
        case .firstPage:
            Command(
                action, String(localized: "First Page"), .dataGrid, context: .dataGrid,
                key: .special(.upArrow, command: true, option: true)
            )
        case .lastPage:
            Command(
                action, String(localized: "Last Page"), .dataGrid, context: .dataGrid,
                key: .special(.downArrow, command: true, option: true)
            )
        case .refresh:
            Command(action, String(localized: "Refresh"), .dataGrid, key: .character("r", command: true))
        case .countRowsExactly:
            Command(action, String(localized: "Count Rows Exactly"), .dataGrid)
        case .export:
            Command(action, String(localized: "Export Tables…"), .dataGrid, key: .character("e", command: true, shift: true))
        case .exportResults:
            Command(
                action, String(localized: "Export Results…"), .dataGrid,
                key: .character("e", command: true, shift: true, option: true)
            )
        case .importData:
            Command(action, String(localized: "Import Data…"), .dataGrid, key: .character("i", command: true, shift: true))
        case .jumpToColumn:
            Command(
                action, String(localized: "Jump to Column…"), .dataGrid, context: .dataGrid,
                key: .character("j", command: true, shift: true)
            )

        // Not Safari's chord: Cmd-[ ] page and indent, Opt-Cmd-[ ] step results, Shift-Cmd-[ ] step tabs, and two menu items cannot share one.
        case .navigateBack:
            Command(action, String(localized: "Back"), .navigation, key: .character("[", command: true, control: true))
        case .navigateForward:
            Command(action, String(localized: "Forward"), .navigation, key: .character("]", command: true, control: true))
        case .newTab:
            Command(action, String(localized: "New Tab"), .navigation, key: .character("t", command: true))
        case .closeTab:
            Command(action, String(localized: "Close Tab"), .navigation, key: .character("w", command: true))
        case .closeOtherTabs:
            Command(action, String(localized: "Close Other Tabs"), .navigation)
        case .closeTabsForOtherDatabases:
            Command(action, String(localized: "Close Tabs for Other Databases"), .navigation)
        case .closeAllTabs:
            Command(action, String(localized: "Close All Tabs"), .navigation)
        case .reopenClosedTab:
            Command(
                action, String(localized: "Reopen Closed Tab"), .navigation,
                key: .character("t", command: true, shift: true)
            )
        case .pinTab:
            Command(action, String(localized: "Pin Tab"), .navigation)
        case .renameTab:
            Command(action, String(localized: "Rename Tab"), .navigation)
        case .keepTabOpen:
            Command(action, String(localized: "Keep Tab Open"), .navigation)
        case .quickSwitcher:
            Command(
                action, String(localized: "Open Quickly…"), .navigation,
                key: .character("o", command: true, shift: true)
            )
        case .toggleTableBrowser:
            Command(action, String(localized: "Show Sidebar"), .navigation, key: .character("0", command: true))
        case .showObjectsNavigator:
            navigator(action, String(localized: "Tables and Views Navigator"), .objects)
        case .showQueriesNavigator:
            navigator(action, String(localized: "Queries Navigator"), .queries)
        case .showHistoryNavigator:
            navigator(action, String(localized: "History Navigator"), .history)
        case .showSearchNavigator:
            navigator(action, String(localized: "Search Navigator"), .search)
        case .toggleInspector:
            Command(
                action, String(localized: "Show Inspector"), .navigation,
                key: .character("i", command: true, option: true)
            )
        case .toggleAssistant:
            Command(
                action, String(localized: "Show Assistant"), .navigation,
                key: .character("a", command: true, option: true)
            )
        case .newAIConversation:
            Command(action, String(localized: "New Conversation"), .navigation)
        case .toggleFilters:
            Command(
                action, String(localized: "Show Filter Bar"), .navigation, context: .dataGrid,
                key: .character("f", command: true, shift: true)
            )
        case .toggleHistory:
            Command(action, String(localized: "Show Query History"), .navigation, key: .character("y", command: true))
        case .toggleResults:
            Command(action, String(localized: "Show Results"), .navigation, key: .character("r", command: true, option: true))
        // Xcode's inspector-pane pattern; Command-1 to 9 stay with the window's tabs.
        case .showDataView:
            viewAs(action, .data, String(localized: "Data View"), "1")
        case .showStructureView:
            viewAs(action, .structure, String(localized: "Structure View"), "2")
        case .showJSONView:
            viewAs(action, .json, String(localized: "JSON View"), "3")
        case .showChartView:
            viewAs(action, .chart, String(localized: "Chart View"), "4")
        case .showMapView:
            viewAs(action, .map, String(localized: "Map View"), "5")
        case .showOutputView:
            viewAs(action, .output, String(localized: "Output View"), "6")
        case .previousResultTab:
            Command(
                action, String(localized: "Previous Result"), .navigation,
                key: .character("[", command: true, option: true)
            )
        case .nextResultTab:
            Command(
                action, String(localized: "Next Result"), .navigation,
                key: .character("]", command: true, option: true)
            )
        case .pinResultTab:
            Command(action, String(localized: "Pin Result"), .navigation, key: .character("p", command: true, option: true))
        case .closeResultTab:
            Command(
                action, String(localized: "Close Result"), .navigation,
                key: .character("w", command: true, shift: true)
            )
        // Control added to Show Connections, as Focus Inspector adds it to Show Inspector.
        case .focusConnections:
            focus(action, String(localized: "Focus Connections"), "0")
        // Command-J avoids the left-hand 4-key chord and accidental Ctrl-Cmd-F fullscreen.
        case .focusSidebarSearch:
            Command(
                action, String(localized: "Focus Sidebar Filter"), .navigation,
                key: .character("j", command: true)
            )
        case .focusObjectList:
            focus(action, String(localized: "Focus Object List"), "l")
        case .focusEditor:
            focus(action, String(localized: "Focus Editor"), "e")
        case .focusResults:
            focus(action, String(localized: "Focus Results"), "r")
        case .focusInspector:
            focus(action, String(localized: "Focus Inspector"), "i")
        case .focusAssistant:
            focus(action, String(localized: "Focus Assistant"), "a")
        case .showPreviousTab:
            Command(
                action, String(localized: "Show Previous Tab"), .navigation,
                key: .character("[", command: true, shift: true)
            )
        case .showNextTab:
            Command(
                action, String(localized: "Show Next Tab"), .navigation,
                key: .character("]", command: true, shift: true)
            )
        // Control-Tab is AppKit's own tab-switching chord, not a system hotkey; window tabs get no default so they never take it.
        case .switchToRecentTab:
            Command(action, String(localized: "Switch to Recent Tab"), .navigation, key: .special(.tab, control: true))
        case .switchToLeastRecentTab:
            Command(
                action, String(localized: "Switch to Least Recent Tab"), .navigation,
                key: .special(.tab, shift: true, control: true)
            )
        case .showPreviousWindowTab:
            Command(action, String(localized: "Show Previous Window Tab"), .navigation)
        case .showNextWindowTab:
            Command(action, String(localized: "Show Next Window Tab"), .navigation)
        case .toggleWorkspaceRail:
            Command(
                action, String(localized: "Show Connections"), .navigation,
                key: .character("0", command: true, option: true)
            )
        case .toggleTabBar:
            Command(action, String(localized: "Always Show Tab Bar"), .navigation)
        case .showPreviousWorkspace:
            Command(
                action, String(localized: "Show Previous Connection"), .navigation,
                key: .special(.upArrow, command: true, control: true)
            )
        case .showNextWorkspace:
            Command(
                action, String(localized: "Show Next Connection"), .navigation,
                key: .special(.downArrow, command: true, control: true)
            )

        // Xcode's keys. Toggle Breakpoint ships unbound: current macOS lists Command-Backslash as a system hotkey, which the recorder refuses.
        case .debugContinue:
            debug(action, String(localized: "Continue"), key: .character("y", command: true, control: true))
        case .debugStepOver:
            debug(action, String(localized: "Step Over"), key: .special(.f6))
        case .debugStepInto:
            debug(action, String(localized: "Step Into"), key: .special(.f7))
        case .debugStepOut:
            debug(action, String(localized: "Step Out"), key: .special(.f8))
        case .toggleBreakpoint:
            debug(action, String(localized: "Toggle Breakpoint"), key: nil)

        // Control with Command: a bare Control chord would be the program's, and Control-digit switches Spaces.
        case .newTerminalTab:
            Command(
                action, String(localized: "New Terminal Tab"), .navigation,
                key: .character("t", command: true, control: true), module: .terminal
            )
        // Named for what the core does: the scrollback goes and every row but the cursor's, which moves to the top.
        case .clearTerminal:
            Command(
                action, String(localized: "Clear to Start"), .editor,
                key: .character("k", command: true, option: true), module: .terminal
            )
        // The shell marks its prompts (OSC 133). Command-Up and Shift-Command-Up move and select in every text view, and
        // a menu item takes its key even while disabled, so the jumps add Option.
        case .selectTerminalCommandOutput:
            Command(action, String(localized: "Select Last Command Output"), .editor, module: .terminal)
        case .previousTerminalPrompt:
            Command(
                action, String(localized: "Jump to Previous Prompt"), .navigation,
                key: .special(.upArrow, command: true, shift: true, option: true), module: .terminal
            )
        case .nextTerminalPrompt:
            Command(
                action, String(localized: "Jump to Next Prompt"), .navigation,
                key: .special(.downArrow, command: true, shift: true, option: true), module: .terminal
            )
        }
    }

    private static func navigator(_ action: ShortcutAction, _ title: String, _ navigator: SidebarNavigator) -> Command {
        let index = SidebarNavigator.allCases.firstIndex(of: navigator) ?? 0
        return Command(action, title, .navigation, key: navigatorKeys[index], menuTitle: navigator.title)
    }

    private static func viewAs(
        _ action: ShortcutAction,
        _ mode: ResultsViewMode,
        _ title: String,
        _ digit: Character
    ) -> Command {
        Command(
            action, title, .navigation,
            key: .character(digit, command: true, option: true),
            menuTitle: mode.displayName
        )
    }

    private static func focus(_ action: ShortcutAction, _ title: String, _ character: Character) -> Command {
        Command(action, title, .navigation, key: .character(character, command: true, option: true, control: true))
    }

    private static func debug(_ action: ShortcutAction, _ title: String, key: BoundKey.Spec?) -> Command {
        Command(action, title, .debug, key: key, module: .routineDebugger)
    }
}
