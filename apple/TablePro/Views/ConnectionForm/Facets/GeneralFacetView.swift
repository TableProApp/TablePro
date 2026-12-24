//
//  GeneralFacetView.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit

struct GeneralFacetView: View {
    @ObservedObject var store: ConnectionEditorStore

    @Environment(\.undoManager) private var undoManager

    init(store: ConnectionEditorStore) {
        self.store = store
    }

    var body: some View {
        if let facet = store.layout.facet(.general) {
            ForEach(facet.sections) { section in
                Section {
                    ForEach(section.rows, id: \.self) { row in
                        rowView(row, in: section)
                            .id(row)
                    }
                } header: {
                    if let title = section.title {
                        Text(verbatim: title)
                    }
                } footer: {
                    FormFooter {
                        if let footer = section.footer {
                            Text(verbatim: footer)
                        } else if let status = socketStatus(for: section) {
                            Text(verbatim: status)
                                .accessibilityIdentifier("connection-form-socket-status")
                        }
                    }
                }
            }
        }
    }

    private func socketStatus(for section: SectionLayout) -> String? {
        guard section.id == "connection", store.usesLocalSocket else { return nil }
        return GeneralSocketStatus.message(
            status: store.localSocketFileStatus,
            socketFile: store.localSocketEndpoint?.socketFile,
            isDirectory: store.traits.localSocketIsDirectory
        )
    }

    @ViewBuilder
    private func rowView(_ row: EditorRow, in section: SectionLayout) -> some View {
        switch row {
        case .plugin(let fieldID):
            PluginFieldRow(fieldID: fieldID, store: store, title: pluginTitle(fieldID, in: section))
                .disabled(store.isDisabled(row))
        case .builtIn(let builtIn):
            builtInRow(builtIn, in: section)
        }
    }

    // A plugin's method picker labelled like its section would read "Authentication" under "Authentication".
    private func pluginTitle(_ fieldID: String, in section: SectionLayout) -> String? {
        guard let label = store.pluginField(fieldID)?.label, let title = section.title,
              label.caseInsensitiveCompare(title) == .orderedSame
        else { return nil }
        return String(localized: "Method")
    }

    @ViewBuilder
    private func builtInRow(_ row: BuiltInRow, in section: SectionLayout) -> some View {
        switch row {
        case .name:
            EditorTextRow(
                String(localized: "Name"),
                text: store.binding(\.name),
                prompt: store.namePrompt,
                row: .builtIn(.name),
                store: store
            )
        case .type:
            GeneralTypeRow(store: store)
        case .environment:
            GeneralEnvironmentRow(store: store)
        case .endpointKind:
            Picker(selection: store.tracking(store.endpointBinding, row: .builtIn(.endpointKind))) {
                Text(String(localized: "Host and Port")).tag(ConnectionDraft.Endpoint.hostAndPort)
                Text(String(localized: "Unix Socket")).tag(ConnectionDraft.Endpoint.localSocket)
            } label: {
                EditorRowLabel(String(localized: "Address"), row: .builtIn(.endpointKind), store: store)
            }
            .accessibilityIdentifier(BuiltInRow.endpointKind.accessibilityIdentifier)
            .editorRowFocus(.builtIn(.endpointKind), store: store)
        case .localSocketPath:
            GeneralSocketPathRow(store: store)
        case .host:
            EditorTextRow(
                String(localized: "Host"),
                text: store.hostBinding(undoManager: undoManager),
                prompt: store.traits.defaultHost ?? "localhost",
                subtitle: ConnectionFieldHelp.host(store.traits, transport: store.draft.transport),
                row: .builtIn(.host),
                store: store
            )
            .disabled(store.isDisabled(.builtIn(.host)))
            if let notice = store.pastedURLNotice {
                GeneralPastedURLNoticeRow(notice: notice, store: store)
            }
        case .port:
            EditorTextRow(
                String(localized: "Port"),
                text: store.portBinding,
                prompt: store.traits.defaultPortText,
                subtitle: ConnectionFieldHelp.port(store.traits),
                row: .builtIn(.port),
                store: store
            )
            .disabled(store.isDisabled(.builtIn(.port)))
        case .portTLSNotice:
            if let notice = store.portTLSNotice {
                GeneralPortTLSNoticeRow(notice: notice, store: store)
            }
        case .databaseFile:
            EditorDatabaseFileRow(
                String(localized: "File Path"),
                path: store.binding(\.database),
                prompt: databaseFilePrompt,
                row: .builtIn(.databaseFile),
                store: store,
                chooseIdentifier: "connection-form-file-browse",
                newIdentifier: "connection-form-file-new"
            )
            .disabled(store.isDisabled(.builtIn(.databaseFile)))
        case .database:
            EditorTextRow(
                store.traits.containerEntityName,
                text: store.binding(\.database),
                prompt: store.traits.databasePrompt,
                subtitle: ConnectionFieldHelp.database,
                row: .builtIn(.database),
                store: store
            )
        case .credentialProfile:
            GeneralCredentialsRows(store: store)
        case .username:
            EditorTextRow(
                String(localized: "Username"),
                text: store.binding(\.credentials.username),
                row: .builtIn(.username),
                store: store
            )
        case .passwordSource:
            GeneralPasswordSourceRows(store: store)
        case .passwordMode:
            GeneralPasswordModeRow(store: store)
        case .password:
            GeneralPasswordRow(store: store)
        case .kerberosNote:
            GeneralKerberosNote(store: store)
        case .pgpassStatus:
            GeneralPgpassStatus(status: store.pgpassStatus)
        default:
            EmptyView()
        }
    }

    private var databaseFilePrompt: String {
        let ext = (store.traits.fileExtensions.first ?? "db").trimmingCharacters(in: CharacterSet(charactersIn: ". "))
        return "/path/to/database.\(ext.isEmpty ? "db" : ext)"
    }
}

// On the pane's Form, once: modifiers on a facet's sections would run for every row.
struct GeneralFacetBehavior: ViewModifier {
    @ObservedObject var store: ConnectionEditorStore

    func body(content: Content) -> some View {
        content
            .onAppear { store.placeInitialFocusIfNeeded() }
            .onChange(of: store.pastedURLNotice?.id) { id in
                guard id != nil else { return }
                redrawHostAfterPaste()
            }
    }

    // A field being edited keeps the text it was given, so Host would show the pasted URL until it lost focus.
    // Ending the edit redraws it from the draft, and the focus goes straight back.
    private func redrawHostAfterPaste() {
        guard let window = store.window, window.firstResponder is NSTextView else { return }
        DispatchQueue.main.async {
            guard window.makeFirstResponder(nil) else { return }
            store.focus(facet: .general, row: .builtIn(.host))
        }
    }
}
