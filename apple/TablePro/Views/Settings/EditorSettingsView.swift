import SwiftUI
import TableProAutocomplete

struct EditorSettingsView: View {
    static let tabWidths = [2, 4, 8]

    @ObservedObject var editor: SettingsSlice<EditorSettings>
    var body: some View {
        SettingsFormPage(identifier: "settings-pane-editor") {
            Section {
                Toggle(isOn: $editor.value.highlightCurrentLine) { SettingsRowLabel(.highlightCurrentLine) }
                    .accessibilityIdentifier("editor-highlight-current-line")
                    .settingsRow(.highlightCurrentLine)
                Toggle(isOn: $editor.value.highlightCurrentStatement) { SettingsRowLabel(.highlightCurrentStatement) }
                    .accessibilityIdentifier("editor-highlight-current-statement")
                    .settingsRow(.highlightCurrentStatement)
                Toggle(isOn: $editor.value.showInvisibleCharacters) { SettingsRowLabel(.editorInvisibles) }
                    .accessibilityIdentifier("editor-show-invisibles")
                    .settingsRow(.editorInvisibles)
                Toggle(isOn: $editor.value.wordWrap) { SettingsRowLabel(.wordWrap) }
                    .accessibilityIdentifier("editor-word-wrap")
                    .settingsRow(.wordWrap)
            } header: {
                Text("Display")
            }

            Section {
                Toggle(isOn: $editor.value.showLineNumbers) { SettingsRowLabel(.lineNumbers) }
                    .accessibilityIdentifier("editor-line-numbers")
                    .settingsRow(.lineNumbers)
                Toggle(isOn: $editor.value.showStatementRunControls) { SettingsRowLabel(.runButtons) }
                    .disabled(!editor.value.showLineNumbers)
                    .accessibilityIdentifier("editor-run-buttons")
                    .settingsRow(.runButtons)
                Toggle(isOn: $editor.value.codeFoldingEnabled) { SettingsRowLabel(.codeFolding) }
                    .accessibilityIdentifier("editor-code-folding")
                    .settingsRow(.codeFolding)
            } header: {
                Text("Gutter")
            }

            Section {
                Picker(selection: $editor.value.keyBindings) {
                    Text("Standard").tag(EditorKeyBindings.standard)
                    Text(verbatim: "Vim").tag(EditorKeyBindings.vim)
                    Text(verbatim: "Emacs").tag(EditorKeyBindings.emacs)
                } label: {
                    SettingsRowLabel(.keyBindings)
                }
                .pickerStyle(.menu)
                .accessibilityIdentifier("key-bindings-picker")
                .settingsRow(.keyBindings)

                Picker(selection: Self.tabWidthBinding($editor.value)) {
                    SettingsChoiceItems(Self.tabWidths, including: editor.value.clampedTabWidth) { width in
                        Text("^[\(width) space](inflect: true)")
                    }
                } label: {
                    SettingsRowLabel(.tabWidth)
                }
                .accessibilityIdentifier("editor-tab-width")
                .settingsRow(.tabWidth)

                // A picker with its own label cuts the longer choices on macOS 13, before the word that tells them apart.
                LabeledContent {
                    Picker(selection: $editor.value.keywordCase) {
                        Text(SQLKeywordCase.matchTypedElseUpper.displayName).tag(SQLKeywordCase.matchTypedElseUpper)
                        Text(SQLKeywordCase.matchTypedElseLower.displayName).tag(SQLKeywordCase.matchTypedElseLower)
                        Divider()
                        Text(SQLKeywordCase.upper.displayName).tag(SQLKeywordCase.upper)
                        Text(SQLKeywordCase.lower.displayName).tag(SQLKeywordCase.lower)
                    } label: {
                        Text(verbatim: SettingsRow.keywordCase.title)
                    }
                    .labelsHidden()
                    .fixedSize()
                    .accessibilityIdentifier("editor-keyword-case")
                } label: {
                    SettingsRowLabel(.keywordCase)
                }
                .settingsRow(.keywordCase)

                Toggle(isOn: $editor.value.queryParametersEnabled) { SettingsRowLabel(.queryParameters) }
                    .accessibilityIdentifier("editor-query-parameters")
                    .settingsRow(.queryParameters)
            } header: {
                Text("Editing")
            }

            Section {
                SettingsDrillRow(route: SettingsRoute.page(.sqlFormatting), title: SettingsPage.sqlFormatting.title)
                    .settingsRow(.drill(.sqlFormatting))
            }
        }
    }

    // Shows the width the editor uses; a pick writes the stored field.
    static func tabWidthBinding(_ editor: Binding<EditorSettings>) -> Binding<Int> {
        Binding(
            get: { editor.wrappedValue.clampedTabWidth },
            set: { editor.wrappedValue.tabWidth = $0 }
        )
    }
}
