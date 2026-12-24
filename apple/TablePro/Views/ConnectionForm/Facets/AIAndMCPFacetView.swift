import SwiftUI

struct AIAndMCPFacetView: View {
    @ObservedObject var store: ConnectionEditorStore

    var body: some View {
        ForEach(sections) { section in
            Section {
                ForEach(section.rows, id: \.self) { row in
                    rowView(row)
                        .id(row)
                }
            } header: {
                if let title = section.title {
                    Text(verbatim: title)
                }
            } footer: {
                FormFooter {
                    if let footer = footer(for: section) {
                        Text(verbatim: footer)
                    }
                }
            }
        }
    }

    private var sections: [SectionLayout] {
        store.layout.facet(.aiAndMCP)?.sections ?? []
    }

    @ViewBuilder
    private func rowView(_ row: EditorRow) -> some View {
        switch row {
        case .builtIn(.externalAccess):
            Picker(selection: store.tracking(store.binding(\.ai.externalAccess), row: row)) {
                ForEach(ExternalAccessLevel.allCases) { level in
                    Text(verbatim: level.displayName).tag(level)
                }
            } label: {
                EditorRowLabel(String(localized: "Access"), row: row, store: store)
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier(row.accessibilityIdentifier)
            .editorRowFocus(row, store: store)
        case .builtIn(.aiPolicy):
            Picker(selection: store.tracking(store.binding(\.ai.policy), row: row)) {
                Text(String(localized: "Use Default"))
                    .tag(AIConnectionPolicy?.none)
                ForEach(AIConnectionPolicy.allCases) { policy in
                    Text(verbatim: policy.displayName)
                        .tag(AIConnectionPolicy?.some(policy))
                }
            } label: {
                EditorRowLabel(String(localized: "Policy"), row: row, store: store)
            }
            .accessibilityIdentifier(row.accessibilityIdentifier)
            .editorRowFocus(row, store: store)
        case .builtIn(.alwaysAllowedTools):
            ForEach(store.draft.ai.alwaysAllowedTools, id: \.self) { tool in
                // As the Assistant's Always Allow button names it.
                let title = ChatToolTitle.title(forTool: tool)
                LabeledContent {
                    Button(String(localized: "Forget")) {
                        store.noteEdited(row)
                        store.forgetAlwaysAllowed(tool)
                    }
                    .accessibilityLabel(String(format: String(localized: "Forget %@"), title))
                } label: {
                    Text(verbatim: title)
                    Text(String(localized: "Always allowed"))
                }
            }
        case .builtIn(.aiRules):
            EditorCodeEditor(text: store.binding(\.ai.rules), language: .plain, row: row, store: store, minHeight: 120)
        case .plugin(let fieldID):
            PluginFieldRow(fieldID: fieldID, store: store)
        default:
            EmptyView()
        }
    }

    // The engine leaves these footers to the view: they read live state the layout does not carry.
    private func footer(for section: SectionLayout) -> String? {
        var paragraphs = section.footer.map { [$0] } ?? []
        if section.rows.contains(.builtIn(.externalAccess)) {
            if section.footer == nil {
                paragraphs.append(String(
                    localized: "Limits what MCP clients, scripts and shortcuts can do with this connection, whatever their token allows."
                ))
            }
            if let note = store.externalClientsReadOnlyNote {
                paragraphs.append(note)
            }
        }
        if section.rows.contains(.builtIn(.aiPolicy)), section.footer == nil {
            var sentences = [String(localized: "Sets when the assistant and MCP clients may read this connection.")]
            if section.rows.contains(.builtIn(.alwaysAllowedTools)) {
                sentences.append(String(localized: "Forget a tool to be asked before it runs again."))
            }
            paragraphs.append(sentences.joined(separator: " "))
        }
        return paragraphs.isEmpty ? nil : paragraphs.joined(separator: "\n")
    }
}
