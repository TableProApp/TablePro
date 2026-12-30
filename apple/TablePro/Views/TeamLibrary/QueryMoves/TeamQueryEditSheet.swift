//
//  TeamQueryEditSheet.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProFFI

internal struct TeamQueryDraft: Equatable {
    var name: String
    var query: String
    var keyword: String
    var folderID: String?

    init(_ query: TeamLibraryQuery) {
        name = query.name
        self.query = query.query
        keyword = query.keyword ?? ""
        folderID = query.folderID
    }

    var isValid: Bool {
        !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    func applied(to origin: TeamQueryOrigin) -> TeamQueryArg {
        var edited = origin.argument
        edited.name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        edited.query = query
        let word = keyword.trimmingCharacters(in: .whitespacesAndNewlines)
        edited.keyword = word.isEmpty ? nil : word
        edited.folderId = folderID
        return edited
    }
}

internal struct TeamQueryFolderChoice: Equatable, Identifiable {
    let id: String
    let title: String

    // Named by its path: a picker has no nesting, and folders at two levels can share a name.
    static func all(_ folders: [TeamLibraryFolder]) -> [TeamQueryFolderChoice] {
        let byID = Dictionary(folders.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return folders.map { folder in
            var names = [folder.name]
            var seen: Set<String> = [folder.id]
            var cursor = folder.parentID
            while let id = cursor, let parent = byID[id], seen.insert(id).inserted {
                names.insert(parent.name, at: 0)
                cursor = parent.parentID
            }
            return TeamQueryFolderChoice(id: folder.id, title: names.joined(separator: " / "))
        }
        .sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
    }
}

// Name, folder, keyword and SQL of the team's own query. Its tab changes the SQL alone.
internal struct TeamQueryEditSheet: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var themeEngine = ThemeEngine.shared
    @State private var draft: TeamQueryDraft
    @State private var isSaving = false
    @State private var failure: String?
    @State private var isGone = false
    @State private var refused: TeamQueryArg?
    @State private var newQuery: FavoriteDialogQuery?
    @State private var isSavedAsNew = false
    @State private var showsConflicts = false
    @FocusState private var isNameFocused: Bool

    private let origin: TeamQueryOrigin
    private let folders: [TeamQueryFolderChoice]
    private let connectionId: UUID

    init(query: TeamLibraryQuery, folders: [TeamLibraryFolder], connectionId: UUID) {
        self.connectionId = connectionId
        origin = TeamQueryOrigin(query)
        self.folders = TeamQueryFolderChoice.all(folders)
        _draft = State(initialValue: TeamQueryDraft(query))
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Edit Saved Query"),
            lead: String(
                format: String(localized: "Everyone in %@ sees the change."),
                QueryMoveText.Names.live.name(of: .team(origin.teamID))
            ),
            primary: DialogAction(
                String(localized: "Save"),
                isEnabled: draft.isValid && !isSaving,
                identifier: "team-query-save",
                perform: save
            ),
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            Form {
                Section {
                    TextField(String(localized: "Name"), text: $draft.name, prompt: Text(String(localized: "Revenue by status")))
                        .focused($isNameFocused)
                        .accessibilityIdentifier("team-query-name")
                    Picker(String(localized: "Folder"), selection: $draft.folderID) {
                        Text(String(localized: "None")).tag(nil as String?)
                        ForEach(folders) { folder in
                            Text(folder.title).tag(folder.id as String?)
                        }
                    }
                    .accessibilityIdentifier("team-query-folder")
                    TextField(String(localized: "Keyword"), text: $draft.keyword, prompt: Text(String(localized: "Optional")))
                        .accessibilityIdentifier("team-query-keyword")
                }
                Section(String(localized: "Query")) {
                    TextValueEditor(
                        text: $draft.query,
                        font: themeEngine.editorFonts.font(ofSize: NSFont.systemFontSize),
                        textContainerInset: .zero,
                        style: .code
                    )
                    .frame(minHeight: 160)
                    .accessibilityLabel(String(localized: "Query"))
                    if let failure {
                        NoticeLabel(failure, severity: .error)
                            .font(.callout)
                    }
                    if isGone {
                        Button(String(localized: "Save as New Query…")) {
                            newQuery = FavoriteDialogQuery(query: draft.query) { isSavedAsNew = true }
                        }
                        .accessibilityIdentifier("team-query-save-as-new")
                    }
                }
            }
            .formStyle(.grouped)
        }
        .fittedSheet(minWidth: 480, idealWidth: 560, minHeight: 440, idealHeight: 540)
        .onAppear { isNameFocused = true }
        .sheet(isPresented: $showsConflicts, onDismiss: { dismiss() }) {
            TeamLibraryFieldConflictSheet(model: TeamLibrary.shared.conflicts)
        }
        // Over this sheet, so a cancelled one leaves the text here.
        .sheet(item: $newQuery, onDismiss: { if isSavedAsNew { dismiss() } }) { item in
            FavoriteEditDialog(connectionId: connectionId, initialQuery: item.query, onSaved: item.onSaved)
        }
    }

    private func save() {
        isSaving = true
        failure = nil
        isGone = false
        Task {
            let edited = draft.applied(to: origin)
            let outcome = await TeamQuerySaving.save(edited, origin: origin, refused: refused, through: .shared)
            isSaving = false
            switch outcome {
            case .saved: dismiss()
            case .conflicts: showsConflicts = true
            case .canceled: break
            case .gone(let reason):
                failure = reason
                isGone = true
            case .refused(let reason):
                failure = reason
                refused = edited
            case .failed(let reason):
                failure = reason
            }
        }
    }
}
