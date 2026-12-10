//
//  GroupEditorSheet.swift
//  TablePro
//

import SwiftUI

internal enum GroupEditorMode {
    case create(parentId: UUID?)
    case edit(ConnectionGroup)
}

internal struct GroupEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var draft: ConnectionGroupFields
    @State private var errorMessage: String?

    private let mode: GroupEditorMode
    private let groups: [ConnectionGroup]
    /// Throwing, because the store refuses a duplicate sibling name, a cycle and a group nested
    /// past the cap. A sheet that dismissed on the attempt left the caller holding the id of a
    /// group that was never saved.
    private let onSave: (ConnectionGroupFields) throws -> Void
    // A sheet AppKit presents ends through its presenter; SwiftUI's dismiss reaches only its own sheets.
    private let onFinish: (() -> Void)?

    internal init(
        mode: GroupEditorMode,
        groups: [ConnectionGroup],
        onFinish: (() -> Void)? = nil,
        onSave: @escaping (ConnectionGroupFields) throws -> Void
    ) {
        self.mode = mode
        self.groups = groups
        self.onFinish = onFinish
        self.onSave = onSave
        switch mode {
        case .create(let parentId):
            _draft = State(initialValue: ConnectionGroupFields(name: "", parentId: parentId))
        case .edit(let group):
            _draft = State(initialValue: ConnectionGroupFields(group))
        }
    }

    // Four fields, so labels with colons in columns, as Disk Utility's short dialogs have them.
    internal var body: some View {
        DialogScaffold(
            title,
            primary: DialogAction(saveTitle, isEnabled: !trimmedName.isEmpty, identifier: "group-editor-save", perform: save),
            cancel: DialogAction(String(localized: "Cancel"), identifier: "group-editor-cancel", perform: close)
        ) {
            Form {
                TextField(String(localized: "Name:"), text: $draft.name, prompt: Text("Group name"))
                    .accessibilityIdentifier("group-editor-name")
                if let errorMessage {
                    NoticeLabel(errorMessage, severity: .error)
                        .font(.callout)
                }
                LabeledContent(String(localized: "Icon:")) {
                    SymbolWell(
                        iconName: $draft.iconName,
                        subject: .group,
                        color: draft.color,
                        accessibilityIdentifier: "group-editor-icon"
                    )
                }
                ConnectionColorPicker(selection: $draft.color, symbolName: "folder.fill") {
                    Text("Color:")
                }
                .fixedSize()
                .accessibilityIdentifier("group-editor-color")
                let entries = parentEntries
                if entries.count > 1 {
                    LabeledContent(String(localized: "Parent Group:")) {
                        GroupPopUpButton(
                            entries: entries,
                            selection: $draft.parentId,
                            accessibilityLabel: String(localized: "Parent Group")
                        )
                        .fixedSize()
                    }
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 360, idealWidth: 420)
        .onChange(of: draft) { _ in errorMessage = nil }
    }

    private func close() {
        if let onFinish {
            onFinish()
        } else {
            dismiss()
        }
    }

    private var title: String {
        switch mode {
        case .create: return String(localized: "New Group")
        case .edit: return String(localized: "Edit Group")
        }
    }

    private var saveTitle: String {
        switch mode {
        case .create: return String(localized: "Create")
        case .edit: return String(localized: "Save")
        }
    }

    private var parentEntries: [GroupMenuEntry] {
        let noneTitle = String(localized: "None (Top Level)")
        switch mode {
        case .create:
            return GroupMenuEntries.forParent(groups: groups, noneTitle: noneTitle)
        case .edit(let group):
            return GroupMenuEntries.forMoving(groupId: group.id, groups: groups, noneTitle: noneTitle)
        }
    }

    private var trimmedName: String {
        draft.name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func save() {
        var saved = draft
        saved.name = trimmedName
        do {
            try onSave(saved)
            close()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
