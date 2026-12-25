import SwiftUI

// What the Query menu runs, published by the key window's query editor while it shows.
struct QueryEditorActions {
    let canRun: Bool
    let isExecuting: Bool
    let canSave: Bool
    // A sheet of the editor's own is up, over every column.
    let isCovered: Bool
    let run: () -> Void
    let runAll: () -> Void
    let stop: () -> Void
    let save: () -> Void
    let clear: () -> Void

    // A table in the detail column and a row pushed over the editor both keep the editor alive, and its text is not
    // what shows.
    static func publishes(isOnScreen: Bool, detail: ConnectionDetail?) -> Bool {
        isOnScreen && detail == .queryEditor
    }
}

struct ConnectionNavigatorActions {
    let canShowQueryEditor: Bool
    let hasDetail: Bool
    let select: (ConnectionNavigator) -> Void
    let showQueryEditor: () -> Void
}

// The search field of the navigator on screen.
struct NavigatorSearchActions {
    let isCovered: Bool
    let focus: () -> Void
}

// Find, aimed at one search field.
struct FindMenuAction {
    let run: () -> Void
}

// The Data menu, published by the table on screen.
struct TableMenuActions {
    let canAddRow: Bool
    let canDeleteSelection: Bool
    let canRefresh: Bool
    let canGoToPreviousPage: Bool
    let canGoToNextPage: Bool
    let canFind: Bool
    let addRow: () -> Void
    let deleteSelection: () -> Void
    let refresh: () -> Void
    let previousPage: () -> Void
    let nextPage: () -> Void
    let find: () -> Void
}

// The library's commands, which need no connection open.
struct LibraryMenuActions {
    let canEditLibrary: Bool
    let offersSample: Bool
    let canOpenConnection: Bool
    let canFind: Bool
    let newConnection: () -> Void
    let openSample: () -> Void
    let welcomeTour: () -> Void
    let settings: () -> Void
    let find: () -> Void
}

// A focused value set inside a full-screen cover never reached the menu bar (measured on iPadOS 27: every item stayed
// disabled). The connection now sits in a split view column, untested on a keyboard, so the scene root still publishes.
@MainActor
@Observable
final class SceneMenuState {
    private(set) var queryEditor: QueryEditorActions?
    private(set) var navigators: ConnectionNavigatorActions?
    private(set) var table: TableMenuActions?
    private(set) var library: LibraryMenuActions?
    private(set) var navigatorSearch: NavigatorSearchActions?
    @ObservationIgnored private var queryEditorOwner: UUID?
    @ObservationIgnored private var navigatorsOwner: UUID?
    @ObservationIgnored private var tableOwner: UUID?
    @ObservationIgnored private var navigatorSearchOwner: UUID?

    func publishQueryEditor(_ actions: QueryEditorActions?, from owner: UUID) {
        queryEditorOwner = owner
        queryEditor = actions
    }

    // A view leaving after another took its place leaves the newer value alone.
    func withdrawQueryEditor(_ owner: UUID) {
        guard queryEditorOwner == owner else { return }
        queryEditorOwner = nil
        queryEditor = nil
    }

    func publishNavigators(_ actions: ConnectionNavigatorActions, from owner: UUID) {
        navigatorsOwner = owner
        navigators = actions
    }

    func withdrawNavigators(_ owner: UUID) {
        guard navigatorsOwner == owner else { return }
        navigatorsOwner = nil
        navigators = nil
    }

    func publishTable(_ actions: TableMenuActions, from owner: UUID) {
        tableOwner = owner
        table = actions
    }

    func withdrawTable(_ owner: UUID) {
        guard tableOwner == owner else { return }
        tableOwner = nil
        table = nil
    }

    func publishNavigatorSearch(_ actions: NavigatorSearchActions, from owner: UUID) {
        navigatorSearchOwner = owner
        navigatorSearch = actions
    }

    func withdrawNavigatorSearch(_ owner: UUID) {
        guard navigatorSearchOwner == owner else { return }
        navigatorSearchOwner = nil
        navigatorSearch = nil
    }

    // The one Find command: which field it reaches is `FindTarget`'s to say.
    func find(
        columnInUse: NavigationSplitViewColumn, visibility: NavigationSplitViewVisibility, isCollapsed: Bool
    ) -> FindMenuAction? {
        guard navigatorSearch?.isCovered != true, queryEditor?.isCovered != true else { return nil }
        var fields: Set<FindTarget> = []
        if library?.canFind == true { fields.insert(.library) }
        if navigatorSearch != nil { fields.insert(.navigator) }
        if table?.canFind == true { fields.insert(.table) }
        let target = FindTarget.resolve(
            columnInUse: columnInUse,
            visibility: visibility,
            isCollapsed: isCollapsed,
            fields: fields,
            detailShowsRow: navigators?.hasDetail == true && table == nil && queryEditor == nil
        )
        switch target {
        case .library: return library.map { FindMenuAction(run: $0.find) }
        case .navigator: return navigatorSearch.map { FindMenuAction(run: $0.focus) }
        case .table: return table.map { FindMenuAction(run: $0.find) }
        case nil: return nil
        }
    }

    // The library stays for the scene's life, so it has no owner to check.
    func publishLibrary(_ actions: LibraryMenuActions) {
        library = actions
    }
}

extension FocusedValues {
    @Entry var queryEditorActions: QueryEditorActions?
    @Entry var connectionNavigatorActions: ConnectionNavigatorActions?
    @Entry var tableMenuActions: TableMenuActions?
    @Entry var libraryMenuActions: LibraryMenuActions?
    @Entry var findMenuAction: FindMenuAction?
}

// The iPadOS menu bar; on iPhone the shortcuts work from a hardware keyboard. Names and shortcuts follow the Mac's
// command registry (`CommandRegistry.swift`). The app menu's Settings item stays the system's, which opens this app's
// page in iPadOS Settings, and Command-comma stays with it.
struct QueryCommands: Commands {
    @FocusedValue(\.queryEditorActions) private var editor
    @FocusedValue(\.connectionNavigatorActions) private var navigators
    @FocusedValue(\.tableMenuActions) private var table
    @FocusedValue(\.libraryMenuActions) private var library
    @FocusedValue(\.findMenuAction) private var find

    var body: some Commands {
        CommandGroup(after: .appSettings) {
            Button("App Settings…") { library?.settings() }
                .disabled(library == nil)
        }
        CommandGroup(after: .newItem) {
            Button("New Connection…") { library?.newConnection() }
                .keyboardShortcut("n", modifiers: .command)
                .disabled(!(library?.canEditLibrary ?? false))
            // One editor per connection, so Command-T shows it rather than starting another, as New Query Tab does on the Mac.
            Button("Query Editor") { navigators?.showQueryEditor() }
                .keyboardShortcut("t", modifiers: .command)
                .disabled(!(navigators?.canShowQueryEditor ?? false))
        }
        CommandGroup(after: .textEditing) {
            Button("Find…") { find?.run() }
                .keyboardShortcut("f", modifiers: .command)
                .disabled(find == nil)
        }
        CommandGroup(before: .sidebar) {
            // One section: loose items placed before the sidebar group came out in reverse on iPadOS 27.
            Section {
                Button("Objects") { navigators?.select(.objects) }
                    .keyboardShortcut("1", modifiers: .command)
                    .disabled(navigators == nil)
                Button("Queries") { navigators?.select(.queries) }
                    .keyboardShortcut("2", modifiers: .command)
                    .disabled(navigators == nil)
                Button("History") { navigators?.select(.history) }
                    .keyboardShortcut("3", modifiers: .command)
                    .disabled(navigators == nil)
            }
        }
        CommandMenu("Query") {
            Button("Run") { editor?.run() }
                .keyboardShortcut(.return, modifiers: .command)
                .disabled(!(editor?.canRun ?? false))
            Button("Run All") { editor?.runAll() }
                .keyboardShortcut(.return, modifiers: [.command, .shift])
                .disabled(!(editor?.canRun ?? false))
            Button("Stop") { editor?.stop() }
                .keyboardShortcut(".", modifiers: .command)
                .disabled(!(editor?.isExecuting ?? false))
            Divider()
            Button("Save Query…") { editor?.save() }
                .disabled(!(editor?.canSave ?? false))
            Button("Clear Query…") { editor?.clear() }
                .disabled(editor == nil)
        }
        CommandMenu("Data") {
            Button("Add Row…") { table?.addRow() }
                .keyboardShortcut("n", modifiers: [.command, .shift])
                .disabled(!(table?.canAddRow ?? false))
            Button("Delete Row…") { table?.deleteSelection() }
                .keyboardShortcut(.delete, modifiers: .command)
                .disabled(!(table?.canDeleteSelection ?? false))
            Divider()
            Button("Refresh") { table?.refresh() }
                .keyboardShortcut("r", modifiers: .command)
                .disabled(!(table?.canRefresh ?? false))
            Divider()
            Button("Previous Page") { table?.previousPage() }
                .keyboardShortcut("[", modifiers: .command)
                .disabled(!(table?.canGoToPreviousPage ?? false))
            Button("Next Page") { table?.nextPage() }
                .keyboardShortcut("]", modifiers: .command)
                .disabled(!(table?.canGoToNextPage ?? false))
        }
        CommandGroup(after: .help) {
            Button("Welcome Tour") { library?.welcomeTour() }
                .disabled(!(library?.canEditLibrary ?? false))
            Button("Open Sample Database") { library?.openSample() }
                .disabled(!(library?.offersSample ?? false) || !(library?.canOpenConnection ?? false))
        }
    }
}
