//
//  FavoriteEditDialog.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProAutocomplete

internal struct FavoriteDialogQuery: Identifiable {
    let id = UUID()
    let query: String
    var onSaved: @MainActor () -> Void = {}
}

internal struct FavoriteEditDialog: View {
    @Environment(\.dismiss) private var dismiss

    let connectionId: UUID
    let favorite: SQLFavorite?
    let initialQuery: String?
    let folderId: UUID?
    let folders: [SQLFavoriteFolder]
    let onSaved: @MainActor () -> Void

    @State private var name: String
    @State private var query: String
    @StateObject private var keywordField = SQLFavoriteKeywordField()
    @State private var isGlobal: Bool
    @State private var selectedFolderId: UUID?
    @State private var isSaving = false
    @State private var loadedFolders: [SQLFavoriteFolder]?
    @State private var originalFolder: SQLFavoriteFolder?
    @ObservedObject private var themeEngine = ThemeEngine.shared

    enum FocusField { case name, keyword }
    @FocusState private var focusedField: FocusField?

    private var isEditing: Bool { favorite != nil }
    private var databaseType: DatabaseType {
        DatabaseManager.shared.session(for: connectionId)?.connection.type ?? .postgresql
    }
    private var effectiveFolders: [SQLFavoriteFolder] { loadedFolders ?? (folders.isEmpty ? nil : folders) ?? [] }
    private var scopeConnectionId: UUID? { isGlobal ? nil : connectionId }

    private var selectableFolders: [SQLFavoriteFolder] {
        SaveQueryFolders.selectable(
            from: effectiveFolders,
            scope: scopeConnectionId,
            original: originalFolder,
            selected: selectedFolderId
        )
    }

    private var hidesFoldersForScope: Bool {
        SaveQueryFolders.hidesFolders(effectiveFolders, scope: scopeConnectionId)
    }

    private var draft: SQLFavoriteEditDraft {
        SQLFavoriteEditDraft(
            name: name,
            query: query,
            keyword: keywordField.keyword,
            folderId: selectedFolderId,
            connectionId: scopeConnectionId
        )
    }

    private var isValid: Bool {
        SQLFavoriteEditValidation.canSave(
            isNameBlank: !name.contains { !$0.isWhitespace },
            isQueryBlank: !query.contains { !$0.isWhitespace },
            sizeValidation: draft.sizeValidation,
            keywordValidation: keywordField.validation
        )
    }

    // Seeded here, not in `onAppear`: there the record's scope arrives as a change to `isGlobal`, whose `onChange`
    // cleared a folder of this connection from a global query before anything was touched.
    init(
        connectionId: UUID,
        favorite: SQLFavorite? = nil,
        initialQuery: String? = nil,
        folderId: UUID? = nil,
        folders: [SQLFavoriteFolder] = [],
        onSaved: @escaping @MainActor () -> Void = {}
    ) {
        self.onSaved = onSaved
        self.connectionId = connectionId
        self.favorite = favorite
        self.initialQuery = initialQuery
        self.folderId = folderId
        self.folders = folders

        let seededQuery = favorite?.query ?? initialQuery ?? ""
        _name = State(initialValue: favorite?.name ?? Self.autoName(for: seededQuery))
        _query = State(initialValue: seededQuery)
        _isGlobal = State(initialValue: favorite.map { $0.connectionId == nil } ?? false)
        _selectedFolderId = State(initialValue: favorite?.folderId ?? folderId)
    }

    private static func autoName(for query: String) -> String {
        query.isEmpty ? "" : SQLFavorite.autoName(from: query)
    }

    var body: some View {
        DialogScaffold(
            isEditing ? String(localized: "Edit Saved Query") : String(localized: "Save Query"),
            lead: lead,
            primary: DialogAction(
                isEditing ? String(localized: "Save") : String(localized: "Save Query"),
                isEnabled: isValid && !isSaving,
                identifier: "save-query-save",
                perform: save
            ),
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            Form {
                identitySection
                querySection
            }
            .formStyle(.grouped)
        }
        .fittedSheet(minWidth: 480, idealWidth: 560, minHeight: 460, idealHeight: 580)
        .onAppear {
            populateKeyword()
            focusedField = .name
            Task {
                if folders.isEmpty {
                    loadedFolders = await SQLFavoriteManager.shared.fetchFolders(connectionId: connectionId)
                }
                await loadOriginalFolder()
            }
        }
    }

    private var lead: String {
        isGlobal
            ? String(localized: "Available in every connection")
            : String(localized: "Available in this connection")
    }

    private var identitySection: some View {
        Section {
            TextField(String(localized: "Name"), text: $name, prompt: Text(String(localized: "Revenue by status")))
                .focused($focusedField, equals: .name)
                .accessibilityIdentifier("save-query-name")

            Picker(String(localized: "Folder"), selection: $selectedFolderId) {
                Text(String(localized: "None")).tag(nil as UUID?)
                if !selectableFolders.isEmpty {
                    Divider()
                }
                ForEach(selectableFolders) { folder in
                    Text(folder.name).tag(folder.id as UUID?)
                }
            }
            .accessibilityIdentifier("save-query-folder")

            if isGlobal && hidesFoldersForScope {
                Text("Only folders available in every connection can hold a global query.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }

            TextField(String(localized: "Keyword"), text: $keywordField.keyword, prompt: Text(String(localized: "Optional")))
                .focused($focusedField, equals: .keyword)
                .onChange(of: keywordField.keyword) { _ in
                    revalidateKeyword()
                }
                .accessibilityIdentifier("save-query-keyword")

            if let message = keywordField.validation.displayText {
                NoticeLabel(message, severity: keywordField.validation.isWarning ? .warning : .error)
                    .font(.callout)
            }

            Toggle(isOn: $isGlobal) {
                Text("Global")
                Text(String(localized: "Available in every connection"))
            }
            .toggleStyle(.switch)
            .onChange(of: isGlobal) { _ in
                revalidateKeyword()
                resolveFolderSelection()
            }
        } footer: {
            FormFooter {
                Text(String(
                    format: String(
                        localized: "After keyword expansion, Tab moves through fields such as %1$@, and %2$@ marks where the cursor ends up."
                    ),
                    "${1:name}",
                    SQLSnippetMarker.token
                ))
                .font(.callout)
                .foregroundStyle(.secondary)
            }
        }
    }

    // A statement saved from a tab or from history shows as it will be saved; the tab is where it is edited (SC-12).
    // A saved query opened for editing, or one started from the Queries navigator, keeps an editable statement, since
    // no tab saves back to a saved query.
    private var showsStatementReadOnly: Bool {
        !isEditing && !(initialQuery ?? "").isEmpty
    }

    @ViewBuilder
    private var querySection: some View {
        Section(String(localized: "Query")) {
            if !showsStatementReadOnly {
                TextValueEditor(
                    text: $query,
                    font: themeEngine.editorFonts.font(ofSize: NSFont.systemFontSize),
                    textContainerInset: .zero,
                    style: .code
                )
                .frame(minHeight: 160)
                .accessibilityLabel(String(localized: "Query"))
            } else {
                CodeViewer(
                    query,
                    databaseType: databaseType,
                    layout: .preview(maxLines: 12),
                    accessibilityIdentifier: "save-query-sql"
                )
            }

            if let message = draft.sizeValidation.displayText {
                NoticeLabel(message, severity: .error)
                    .font(.callout)
            }
        }
    }

    // The keyword field is an observable object of its own, so it has nothing to trigger and fills once on screen.
    private func populateKeyword() {
        keywordField.keyword = favorite?.keyword ?? ""
    }

    // Read without the scope filter: a query saved before the containment rule can sit in another connection's
    // folder, and a picker with no row for its selection would save that nothing over the placement.
    private func loadOriginalFolder() async {
        guard let folderId = selectedFolderId else { return }
        if let known = effectiveFolders.first(where: { $0.id == folderId }) {
            originalFolder = known
            return
        }
        originalFolder = await SQLFavoriteManager.shared.fetchFolder(id: folderId)
    }

    private func resolveFolderSelection() {
        guard let folderId = selectedFolderId else { return }
        let known = effectiveFolders.first(where: { $0.id == folderId }) ?? originalFolder
        guard let known, known.id == folderId else { return }
        guard !SQLFavoriteScopeRule.folder(known.connectionId, canHold: scopeConnectionId) else { return }
        selectedFolderId = nil
    }

    private func revalidateKeyword() {
        Task {
            await keywordField.validate(
                connectionId: isGlobal ? nil : connectionId,
                excludingFavoriteId: favorite?.id
            )
        }
    }

    // MARK: - Save

    private func save() {
        guard isValid else { return }
        isSaving = true
        let draft = self.draft

        Task { @MainActor in
            let success: Bool
            if let existing = favorite {
                success = await SQLFavoriteManager.shared.updateFavorite(draft.applied(to: existing, at: Date()))
            } else {
                success = await SQLFavoriteManager.shared.addFavorite(draft.newFavorite())
            }
            if success {
                onSaved()
                dismiss()
            } else {
                isSaving = false
            }
        }
    }
}
