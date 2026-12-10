import SwiftUI
import TableProEditorKit
import TableProGrammars
import TableProPluginKit

// The trigger text in the editor, staged with the table's other changes when the sheet closes; Save runs it.
struct TriggerEditorView: View {
    @ObservedObject private var editorSettings = AppSettingsManager.shared.editorSlice
    enum Mode: Equatable {
        case create
        case edit(name: String)
    }

    let tableName: String
    let databaseType: DatabaseType
    let mode: Mode
    let onDone: (String) -> Void
    let onCancel: () -> Void

    @State private var sql: String
    @State private var editorState = SourceEditorState()
    @State private var editorConfiguration: SourceEditorConfiguration
    @AppStorage(TriggerEditorView.fontSizeKey, store: AppStorageEnvironment.shared.defaults)
    private var fontSize = TriggerEditorView.defaultFontSize

    // The Structure tab's DDL pane writes its zoom here too.
    static let fontSizeKey = "structureCodeFontSize"
    static let defaultFontSize = 13.0

    init(
        tableName: String,
        databaseType: DatabaseType,
        mode: Mode,
        initialSQL: String,
        onDone: @escaping (String) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.tableName = tableName
        self.databaseType = databaseType
        self.mode = mode
        self.onDone = onDone
        self.onCancel = onCancel
        self._sql = State(wrappedValue: initialSQL)
        self._editorConfiguration = State(wrappedValue: Self.initialConfiguration())
    }

    // The State is seeded once, here, so it reads the store; `fontSize` only follows later zooms.
    static func initialConfiguration(
        in defaults: UserDefaults = AppStorageEnvironment.shared.defaults
    ) -> SourceEditorConfiguration {
        makeConfiguration(fontSize: defaults.object(forKey: fontSizeKey) as? Double ?? defaultFontSize)
    }

    private var title: String {
        switch mode {
        case .create: String(localized: "New Trigger")
        case .edit(let name): String(format: String(localized: "Edit \u{201C}%@\u{201D}"), name)
        }
    }

    private var primaryTitle: String {
        mode == .create ? String(localized: "Add Trigger") : String(localized: "Done")
    }

    private var isBlank: Bool {
        sql.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        DialogScaffold(
            title,
            lead: String(format: String(localized: "On \u{201C}%@\u{201D}. Runs when you save changes."), tableName),
            primary: DialogAction(primaryTitle, isEnabled: !isBlank, identifier: "trigger-editor-primary") { onDone(sql) },
            cancel: DialogAction(String(localized: "Cancel"), identifier: "trigger-editor-cancel") { onCancel() }
        ) {
            SourceEditor(
                $sql,
                language: PluginManager.shared.editorLanguage(for: databaseType).treeSitterLanguage,
                configuration: editorConfiguration,
                state: $editorState,
                foldProvider: FoldProviderResolver.provider(for: databaseType)
            )
            .frame(minHeight: 240)
            .accessibilityIdentifier("trigger-editor-text")
        }
        .fittedSheet(minWidth: 560, idealWidth: 760, minHeight: 420, idealHeight: 560)
        .onReceive(AppEvents.shared.themeChanged) { _ in
            editorConfiguration = Self.makeConfiguration(fontSize: fontSize)
        }
        .onChange(of: fontSize) { newSize in
            editorConfiguration = Self.makeConfiguration(fontSize: newSize)
        }
        .onChange(of: editorSettings.value) { _ in
            editorConfiguration = Self.makeConfiguration(fontSize: fontSize)
        }
    }

    private static func makeConfiguration(fontSize: Double) -> SourceEditorConfiguration {
        SourceEditorConfiguration(
            appearance: .init(
                theme: ThemeEngine.shared.makeEditorTheme(),
                font: NSFont.monospacedSystemFont(ofSize: CGFloat(fontSize), weight: .regular),
                wrapLines: false
            ),
            behavior: .init(isEditable: true),
            layout: .init(contentInsets: NSEdgeInsets(top: 4, left: 4, bottom: 4, right: 4)),
            peripherals: EditorPeripherals.inline(
                lineNumbers: true,
                folding: AppSettingsManager.shared.editor.codeFoldingEnabled,
                invisibleCharacters: AppSettingsManager.shared.editor.showInvisibleCharacters
            )
        )
    }
}
