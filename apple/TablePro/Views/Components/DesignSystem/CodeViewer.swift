import SwiftUI

// Read-only code in the editor's grammar and theme (editor.md, A static code view highlights like the editor).
// The text view's own selection serves Edit > Copy and Select All, and AppKit's find bar serves Edit > Find,
// so the viewer carries no buttons of its own (CC-8).
struct CodeViewer: View {
    let text: String
    let databaseType: DatabaseType
    var accessibilityIdentifier = "code-viewer"

    init(_ text: String, databaseType: DatabaseType, accessibilityIdentifier: String = "code-viewer") {
        self.text = text
        self.databaseType = databaseType
        self.accessibilityIdentifier = accessibilityIdentifier
    }

    var body: some View {
        HighlightedSQLTextView(
            sql: text,
            databaseType: databaseType,
            accessibilityIdentifier: accessibilityIdentifier,
            accessibilityLabel: String(localized: "Code"),
            lineLayout: .wrapped,
            usesFindBar: true
        )
    }
}
