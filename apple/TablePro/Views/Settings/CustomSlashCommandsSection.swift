import SwiftUI

// AI > Slash Commands.
struct SlashCommandsPage: View {
    private struct Editing: Identifiable {
        let command: CustomSlashCommand
        let isNew: Bool

        var id: UUID { command.id }
    }

    @ObservedObject var storage: CustomSlashCommandStorage
    @State private var selection: UUID?
    @State private var editing: Editing?
    @State private var removal: SettingsRemoval?

    var body: some View {
        SettingsListPage(
            identifier: SettingsPage.slashCommands.pageIdentifier,
            note: String(localized: "Type / in the chat to run one. A template can use {{query}}, {{schema}}, {{database}} and {{body}}.")
        ) {
            List(selection: $selection) {
                ForEach(storage.commands) { command in
                    SettingsListRowLabel(title: "/\(command.name)", detail: command.description)
                        .tag(command.id)
                    .accessibilityIdentifier("slash-command-\(command.id.uuidString)")
                }
            }
            .accessibilityIdentifier("slash-commands-list")
            .settingsListCommands(
                selection: selection,
                onEdit: edit,
                removeTitle: String(localized: "Delete…"),
                onRemove: requestRemoval
            )
        } emptyState: {
            if storage.commands.isEmpty {
                UnavailableStateView(
                    String(localized: "No Slash Commands"),
                    systemImage: "text.badge.plus",
                    description: Text("Add one to reuse a prompt in the chat.")
                )
            }
        } bar: {
            SettingsListBar(
                addLabel: String(localized: "Add Command…"),
                removeLabel: String(localized: "Delete…"),
                canRemove: selection != nil,
                addIdentifier: "slash-command-add",
                removeIdentifier: "slash-command-remove",
                onAdd: { editing = Editing(command: CustomSlashCommand(), isNew: true) },
                onRemove: { if let selection { requestRemoval(selection) } },
                actionsIdentifier: "slash-command-actions",
                actions: {
                    Button(String(localized: "Edit…")) { if let selection { edit(selection) } }
                        .disabled(selection == nil)
                }
            )
        }
        .sheet(item: $editing) { editing in
            CustomSlashCommandEditorSheet(
                initial: editing.command,
                isCreating: editing.isNew,
                isDuplicate: { name in storage.isDuplicate(name, excluding: editing.isNew ? nil : editing.command.id) },
                onSave: { command in save(command, isNew: editing.isNew) }
            )
        }
        .settingsRemovalPrompt($removal)
        .onChange(of: storage.commands.map(\.id)) { ids in
            if let selection, !ids.contains(selection) { self.selection = nil }
        }
    }

    private func edit(_ id: UUID) {
        guard let command = storage.commands.first(where: { $0.id == id }) else { return }
        editing = Editing(command: command, isNew: false)
    }

    private func requestRemoval(_ id: UUID) {
        guard let command = storage.commands.first(where: { $0.id == id }) else { return }
        let storage = storage
        removal = SettingsRemoval(
            title: String(format: String(localized: "Delete “/%@”?"), command.name),
            message: String(localized: "The command is removed from this Mac and from every Mac that syncs settings. This cannot be undone.")
        ) {
            storage.delete(id: id)
        }
    }

    // Returns the error to show in the sheet, or nil once the command is stored.
    private func save(_ command: CustomSlashCommand, isNew: Bool) -> String? {
        do {
            if isNew {
                try storage.add(command)
            } else {
                try storage.update(command)
            }
            editing = nil
            return nil
        } catch {
            return error.localizedDescription
        }
    }
}

struct CustomSlashCommandEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var draft: CustomSlashCommand
    @State private var saveError: String?

    private let isCreating: Bool
    private let isDuplicate: (String) -> Bool
    private let onSave: (CustomSlashCommand) -> String?

    init(
        initial: CustomSlashCommand,
        isCreating: Bool,
        isDuplicate: @escaping (String) -> Bool,
        onSave: @escaping (CustomSlashCommand) -> String?
    ) {
        _draft = State(initialValue: initial)
        self.isCreating = isCreating
        self.isDuplicate = isDuplicate
        self.onSave = onSave
    }

    // A leading slash is what the chat types, not part of the name.
    static func normalizedName(_ name: String) -> String {
        var trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("/") {
            trimmed.removeFirst()
        }
        return trimmed
    }

    private var name: String {
        Self.normalizedName(draft.name)
    }

    private var duplicates: Bool {
        !name.isEmpty && isDuplicate(name)
    }

    private var canSave: Bool {
        var normalized = draft
        normalized.name = name
        return normalized.isValid && !duplicates
    }

    var body: some View {
        DialogScaffold(
            isCreating ? String(localized: "New Slash Command") : String(localized: "Edit Slash Command"),
            primary: DialogAction(
                isCreating ? String(localized: "Add") : String(localized: "Save"),
                isEnabled: canSave,
                identifier: "slash-command-save",
                perform: save
            ),
            cancel: DialogAction(String(localized: "Cancel"), identifier: "slash-command-cancel") { dismiss() }
        ) {
            Form {
                Section {
                    TextField(text: $draft.name, prompt: Text(verbatim: "summarize")) {
                        Text("Name")
                        nameNotice
                    }
                    .accessibilityIdentifier("slash-command-name")
                    TextField(text: $draft.description, prompt: Text("Optional")) {
                        Text("Description")
                    }
                    .accessibilityIdentifier("slash-command-description")
                }
                Section {
                    TextEditor(text: $draft.promptTemplate)
                        .font(.body.monospaced())
                        .frame(minHeight: 140)
                        .accessibilityLabel(String(localized: "Prompt template"))
                        .accessibilityIdentifier("slash-command-template")
                    SettingsHelpRow(
                        """
                        Use {{query}} for the current editor query, {{schema}} for the active schema, \
                        {{database}} for the active database name, and {{body}} for any text typed after the command.
                        """
                    )
                } header: {
                    Text("Prompt Template")
                }
            }
            .formStyle(.grouped)
        }
        .frame(minWidth: 480, minHeight: 400)
        .alert(
            String(localized: "Couldn't Save the Command"),
            isPresented: saveErrorBinding,
            presenting: saveError
        ) { _ in
            Button(String(localized: "OK"), role: .cancel) {
                saveError = nil
            }
        } message: { message in
            Text(verbatim: message)
        }
    }

    @ViewBuilder
    private var nameNotice: some View {
        if duplicates {
            NoticeLabel(String(format: String(localized: "A command named “/%@” already exists."), name))
        } else if SlashCommand.isBuiltIn(name: name) {
            NoticeLabel(String(
                format: String(localized: "/%@ is a built-in command. Typing it runs the built-in; this one runs only from the command menu."),
                name.lowercased()
            ))
        }
    }

    private var saveErrorBinding: Binding<Bool> {
        Binding(
            get: { saveError != nil },
            set: { if !$0 { saveError = nil } }
        )
    }

    private func save() {
        var command = draft
        command.name = name
        command.description = draft.description.trimmingCharacters(in: .whitespacesAndNewlines)
        guard command.isValid, !duplicates else { return }
        saveError = onSave(command)
    }
}
