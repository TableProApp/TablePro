import Foundation

nonisolated struct FeatureHighlight: Identifiable, Sendable {
    let id: String
    let systemImage: String
    let title: LocalizedStringResource
    let message: LocalizedStringResource
}

nonisolated enum FeatureHighlights {
    static func release(_ version: String) -> [FeatureHighlight]? {
        releases[version]
    }

    // Keyed by the exact version that ships them (RELEASING.md, iOS). A version without an entry shows no What's New.
    static let releases: [String: [FeatureHighlight]] = [
        "1.4.0": [
            FeatureHighlight(
                id: "sort-filter",
                systemImage: "arrow.up.arrow.down",
                title: "Sort and Filter Tables",
                message: "Tap a column header in the grid to sort. A filter can match all of its conditions or any of them."
            ),
            FeatureHighlight(
                id: "results",
                systemImage: "rectangle.bottomhalf.inset.filled",
                title: "Results Under Your Query",
                message: "On iPhone, results open in a sheet below the editor, so you can read both."
            ),
            FeatureHighlight(
                id: "menu-bar",
                systemImage: "keyboard",
                title: "Menu Bar and Shortcuts on iPad",
                message: "Run queries, add rows, and change pages from the menu bar or a keyboard."
            ),
            FeatureHighlight(
                id: "location",
                systemImage: "cylinder.split.1x2",
                title: "Database and Schema in View",
                message: "The database and schema show under the title of every table and query."
            )
        ],
        "1.0": [
            FeatureHighlight(
                id: "sample",
                systemImage: "music.note.list",
                title: "Sample Database",
                message: "Explore a music store database without connecting to a server."
            ),
            FeatureHighlight(
                id: "sync",
                systemImage: "icloud",
                title: "Syncs with Your Mac",
                message: "Connections, groups, and tags from TablePro on your Mac appear here over iCloud."
            ),
            FeatureHighlight(
                id: "live-activity",
                systemImage: "lock.iphone",
                title: "Queries on the Lock Screen",
                message: "A running query shows its time and row count in a Live Activity."
            ),
            FeatureHighlight(
                id: "shortcuts",
                systemImage: "apps.iphone",
                title: "Shortcuts and Widgets",
                message: "Open a connection or add rows from Shortcuts, Siri, and the Home Screen."
            )
        ]
    ]
}
