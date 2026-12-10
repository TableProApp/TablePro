import SwiftUI

// Read-only code in the editor's grammar and theme (editor.md, A static code view highlights like the editor).
// The text view's own selection serves Edit > Copy and Select All, and AppKit's find bar serves Edit > Find,
// so the viewer carries no buttons of its own (CC-8). A pane that shows an object's source registers it as
// `ShownCode`, which File > Save As and File > Open in New Query Tab read.
struct CodeViewer: View {
    enum Layout: Equatable {
        // A statement under a form: wraps, grows with its text up to the line count, then scrolls.
        case preview(maxLines: Int)
        // Fills its pane and wraps.
        case wrapped
        // A whole definition: the editor read-only, with line numbers, folding and View > Zoom on one stored size.
        case source
    }

    let text: String
    let databaseType: DatabaseType
    var layout: Layout = .wrapped
    var highlighting: HighlightedSQLTextView.Highlighting = .engine
    var accessibilityIdentifier = "code-viewer"

    init(
        _ text: String,
        databaseType: DatabaseType,
        layout: Layout = .wrapped,
        highlighting: HighlightedSQLTextView.Highlighting = .engine,
        accessibilityIdentifier: String = "code-viewer"
    ) {
        self.text = text
        self.databaseType = databaseType
        self.layout = layout
        self.highlighting = highlighting
        self.accessibilityIdentifier = accessibilityIdentifier
    }

    var body: some View {
        switch layout {
        case .source:
            CodeSourceView(text: text, databaseType: databaseType)
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier(accessibilityIdentifier)
        case .wrapped:
            textView(lineLayout: .wrapped)
        case .preview(let maxLines):
            textView(lineLayout: .fitted(maxLines: maxLines))
        }
    }

    private func textView(lineLayout: HighlightedSQLTextView.LineLayout) -> some View {
        HighlightedSQLTextView(
            sql: text,
            databaseType: databaseType,
            highlighting: highlighting,
            accessibilityIdentifier: accessibilityIdentifier,
            accessibilityLabel: String(localized: "Code"),
            lineLayout: lineLayout,
            usesFindBar: true
        )
    }
}

private struct CodeSourceView: View {
    let text: String
    let databaseType: DatabaseType

    @AppStorage(CodeTextSize.key, store: AppStorageEnvironment.shared.defaults)
    private var fontSize: Double = CodeTextSize.defaultSize

    var body: some View {
        DDLTextView(ddl: text, fontSize: $fontSize, databaseType: databaseType)
    }
}
