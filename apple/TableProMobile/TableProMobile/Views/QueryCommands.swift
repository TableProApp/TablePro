import SwiftUI

// What the Query menu runs, published by the key window's query editor while it shows.
struct QueryEditorActions {
    let runTitle: String
    let canRun: Bool
    let isExecuting: Bool
    let run: () -> Void
    let runAll: () -> Void
    let stop: () -> Void
    let clear: () -> Void

    // A table in the detail column and a row pushed over the editor both keep the editor alive, and its text is not
    // what shows.
    static func publishes(isOnScreen: Bool, detail: ConnectionDetail?) -> Bool {
        isOnScreen && detail == .queryEditor
    }
}

struct ConnectionNavigatorActions {
    let select: (ConnectionNavigator) -> Void
}

// A focused value set inside a full-screen cover never reached the menu bar (measured on iPadOS 27: every item stayed
// disabled). The connection now sits in a split view column, untested on a keyboard, so the scene root still publishes.
@MainActor
@Observable
final class SceneMenuState {
    private(set) var queryEditor: QueryEditorActions?
    private(set) var navigators: ConnectionNavigatorActions?
    @ObservationIgnored private var queryEditorOwner: UUID?
    @ObservationIgnored private var navigatorsOwner: UUID?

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
}

extension FocusedValues {
    @Entry var queryEditorActions: QueryEditorActions?
    @Entry var connectionNavigatorActions: ConnectionNavigatorActions?
}

// The iPadOS menu bar lists these with their shortcuts; on iPhone the shortcuts work from a hardware keyboard.
struct QueryCommands: Commands {
    @FocusedValue(\.queryEditorActions) private var actions
    @FocusedValue(\.connectionNavigatorActions) private var navigators

    var body: some Commands {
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
            Button(actions?.runTitle ?? String(localized: "Run Statement")) { actions?.run() }
                .keyboardShortcut(.return, modifiers: .command)
                .disabled(!(actions?.canRun ?? false))
            Button("Run All Statements") { actions?.runAll() }
                .keyboardShortcut(.return, modifiers: [.command, .shift])
                .disabled(!(actions?.canRun ?? false))
            Button("Stop") { actions?.stop() }
                .keyboardShortcut(".", modifiers: .command)
                .disabled(!(actions?.isExecuting ?? false))
            Divider()
            Button("Clear Query") { actions?.clear() }
                .disabled(actions == nil)
        }
    }
}
