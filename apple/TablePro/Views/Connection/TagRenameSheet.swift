//
//  TagRenameSheet.swift
//  TablePro
//

import SwiftUI

// Finder's Rename Tag edits the name in place; a token field has no place to edit a tag every connection shares.
struct TagRenameSheet: View {
    private let name: String
    // AppKit presents this sheet, so it ends through its presenter; SwiftUI's dismiss reaches only its own sheets.
    private let onFinish: @MainActor () -> Void
    // Throwing, because the store refuses a name another tag holds.
    private let onRename: (String) throws -> Void

    @State private var newName: String
    @State private var errorMessage: String?

    init(name: String, onFinish: @escaping @MainActor () -> Void, onRename: @escaping (String) throws -> Void) {
        self.name = name
        self.onFinish = onFinish
        self.onRename = onRename
        _newName = State(initialValue: name)
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Rename Tag “%@”"), LoadableExtensionPrompt.singleLine(name)),
            lead: String(localized: "Every connection with this tag shows the new name."),
            primary: DialogAction(
                String(localized: "Rename"),
                isEnabled: !ConnectionTagTokens.normalized(newName).isEmpty,
                identifier: "tag-rename-save",
                perform: rename
            ),
            cancel: DialogAction(String(localized: "Cancel"), identifier: "tag-rename-cancel", perform: onFinish)
        ) {
            Form {
                TextField(String(localized: "Name:"), text: $newName, prompt: Text("Tag name"))
                    .accessibilityIdentifier("tag-rename-name")
                if let errorMessage {
                    NoticeLabel(errorMessage, severity: .error)
                        .font(.callout)
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 380, idealWidth: 440)
        .onChange(of: newName) { _ in errorMessage = nil }
    }

    // Unchanged is not a rename, so a name an import spelled its own way keeps its spelling.
    private func rename() {
        do {
            if newName != name {
                try onRename(ConnectionTagTokens.normalized(newName))
            }
            onFinish()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
