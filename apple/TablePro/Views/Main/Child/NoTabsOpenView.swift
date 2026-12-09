//
//  NoTabsOpenView.swift
//  TablePro
//

import SwiftUI

// The editor area of a connection with no tab open, worded here so the strings and keys are tested without a view.
enum NoTabsOpenState {
    static func paneState(
        keyboard: KeyboardSettings,
        newQueryTab: @escaping @MainActor () -> Void,
        openTable: @escaping @MainActor () -> Void
    ) -> PaneState {
        .empty(PaneState.Empty(
            title: String(localized: "No Tabs Open"),
            message: String(localized: "Open a table from the sidebar or start a query."),
            systemImage: "tablecells",
            primary: PaneAction(
                keyboard.shortcutHint(String(localized: "New Query Tab"), for: .newTab),
                identifier: "no-tabs-new-query-tab",
                perform: newQueryTab
            ),
            secondary: [
                PaneAction(
                    keyboard.shortcutHint(String(localized: "Open Table…"), for: .quickSwitcher),
                    identifier: "no-tabs-open-table",
                    perform: openTable
                ),
            ]
        ))
    }
}

// Observes the key bindings, so a shortcut rebound in Settings retitles the buttons at once.
struct NoTabsOpenView: View {
    @ObservedObject private var keyboard = AppSettingsManager.shared.keyboardSlice

    let newQueryTab: @MainActor () -> Void
    let openTable: @MainActor () -> Void

    var body: some View {
        StatePane(NoTabsOpenState.paneState(keyboard: keyboard.value, newQueryTab: newQueryTab, openTable: openTable))
    }
}
