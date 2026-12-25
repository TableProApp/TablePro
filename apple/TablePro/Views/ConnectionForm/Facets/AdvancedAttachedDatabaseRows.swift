import AppKit
import SwiftUI

// The attached databases as a list in their section; the entries keep ids across edits, the stored value does not.
struct AdvancedAttachedDatabaseRows: View {
    let fieldID: String
    @ObservedObject var store: ConnectionEditorStore

    @State private var model = AttachedDatabaseListModel(encoded: "")
    @State private var selection: Set<UUID> = []
    @State private var renaming: UUID?
    @FocusState private var focusedEntry: UUID?

    private var row: EditorRow { .plugin(fieldID: fieldID) }
    private var value: Binding<String> { store.pluginFieldBinding(fieldID) }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            EditorOrderedList(
                entries: model.rows,
                selection: $selection,
                identifier: "connection-attached-databases",
                accessibilityLabel: String(localized: "Attached Databases"),
                addHelp: String(localized: "Attach Database…"),
                removeHelp: String(localized: "Remove the selected databases"),
                onAdd: { Task { await attach() } },
                onRemove: remove,
                onMove: move,
                onPrimaryAction: { renaming = $0 },
                lines: { AttachedDatabaseFileIssue.issue(forPath: $0.path) == nil ? 2 : 3 }
            ) { entry, index in
                EditorFileRowLabel(path: entry.path, notice: AttachedDatabaseFileIssue.issue(forPath: entry.path)?.message) {
                    name(of: entry, index: index)
                }
            } menu: { ids in
                if ids.count == 1, let id = ids.first {
                    Button(String(localized: "Rename")) { renaming = id }
                    Button(String(localized: "Change File…")) { Task { await changeFile(of: id) } }
                    Button(String(localized: "Show in Finder")) { reveal(id) }
                    Divider()
                }
                if !ids.isEmpty {
                    Button(String(localized: "Remove")) { remove(ids) }
                }
            }

            if model.isUnreadable {
                NoticeLabel(String(localized: "The saved list could not be read. Adding a database replaces it."))
            }
            if let issue = store.revealedIssue(for: row) {
                NoticeLabel(issue.message, severity: issue.noticeSeverity)
            }
        }
        .onAppear(perform: reload)
        .onChange(of: value.wrappedValue) { _ in reload() }
        .onEditorFocusRequest(row, store: store) { selection = Set(model.rows.first.map { [$0.id] } ?? []) }
    }

    // The name a statement reaches it by; double-click or Rename edits it in place, as Finder renames.
    @ViewBuilder
    private func name(of entry: AttachedDatabaseRow, index: Int) -> some View {
        if renaming == entry.id {
            TextField(text: nameBinding(for: entry.id), prompt: Text(String(localized: "Name"))) {
                Text(String(localized: "Name"))
            }
            .labelsHidden()
            .textFieldStyle(.roundedBorder)
            .autocorrectionDisabled()
            .focused($focusedEntry, equals: entry.id)
            .onAppear { focusedEntry = entry.id }
            .onSubmit { renaming = nil }
            .onExitCommand { renaming = nil }
            .onChange(of: focusedEntry) { focused in
                if focused != entry.id { renaming = nil }
            }
            .accessibilityIdentifier("connection-attached-database-\(index)-name")
        } else {
            Text(verbatim: entry.name.isEmpty ? String(localized: "Untitled") : entry.name)
                .help(String(localized: "The name a statement uses for this database, as in name.table. Double-click to rename."))
                .accessibilityIdentifier("connection-attached-database-\(index)-name")
        }
    }

    private func nameBinding(for id: UUID) -> Binding<String> {
        Binding(
            get: { model.rows.first { $0.id == id }?.name ?? "" },
            set: { newValue in
                model.setName(newValue, for: id)
                commit()
            }
        )
    }

    private func reload() {
        guard !model.matches(encoded: value.wrappedValue) else { return }
        model = AttachedDatabaseListModel(encoded: value.wrappedValue)
    }

    private func commit() {
        store.noteEdited(row)
        let encoded = model.encoded
        guard value.wrappedValue != encoded else { return }
        value.wrappedValue = encoded
    }

    private func move(_ source: IndexSet, _ destination: Int) {
        model.move(fromOffsets: source, toOffset: destination)
        commit()
    }

    private func remove(_ ids: Set<UUID>) {
        _ = model.remove(ids)
        selection.subtract(ids)
        commit()
    }

    private func reveal(_ id: UUID) {
        guard let entry = model.rows.first(where: { $0.id == id }) else { return }
        RecoveryActionPerformer.reveal(URL(fileURLWithPath: (entry.path as NSString).expandingTildeInPath))
    }

    private func attach() async {
        let paths = await chooseFiles(
            title: String(localized: "Attach Database"),
            prompt: String(localized: "Attach"),
            message: String(localized: "Choose the database files to attach each time this connection opens."),
            allowsMultipleSelection: true
        )
        guard !paths.isEmpty else { return }
        selection = model.add(paths: paths)
        commit()
    }

    // The entry keeps its name and its place; only the file it names changes.
    private func changeFile(of id: UUID) async {
        guard let entry = model.rows.first(where: { $0.id == id }) else { return }
        let paths = await chooseFiles(
            title: String(localized: "Change File"),
            prompt: String(localized: "Choose"),
            message: String(format: String(localized: "Choose the database file to attach as “%@”."), entry.name),
            allowsMultipleSelection: false,
            currentPath: entry.path
        )
        guard let path = paths.first else { return }
        model.setPath(path, for: id)
        commit()
    }

    private func chooseFiles(
        title: String,
        prompt: String,
        message: String,
        allowsMultipleSelection: Bool,
        currentPath: String = ""
    ) async -> [String] {
        let panel = NSOpenPanel()
        let rule = DatabaseFileBrowseRule.forType(store.draft.type, extensions: store.traits.fileExtensions)
        let filter = PanelEnableFilter(isEnabled: rule.isEnabled, validate: rule.validate)
        panel.title = title
        panel.prompt = prompt
        panel.message = message
        panel.allowsMultipleSelection = allowsMultipleSelection
        panel.canChooseDirectories = false
        panel.directoryURL = DatabaseFileLocation(path: currentPath).existingFolder
        panel.delegate = filter
        let response = await EditorFilePanel.present(panel, in: EditorFilePanel.window(for: store))
        withExtendedLifetime(filter) {}
        guard response == .OK else { return [] }
        return panel.urls.map { $0.path(percentEncoded: false) }
    }
}
