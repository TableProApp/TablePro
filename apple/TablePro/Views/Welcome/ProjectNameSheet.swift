//
//  ProjectNameSheet.swift
//  TablePro
//

import SwiftUI

internal struct ProjectNameSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var errorMessage: String?

    // Throwing, because the store refuses an empty name and one another project holds.
    let onCreate: (String) throws -> Void

    var body: some View {
        DialogScaffold(
            String(localized: "New Project"),
            lead: String(localized: "A project shows only its own connections in the list, in search and in history."),
            primary: DialogAction(
                String(localized: "Create"),
                isEnabled: !trimmedName.isEmpty,
                identifier: "project-name-create",
                perform: create
            ),
            cancel: DialogAction(String(localized: "Cancel"), identifier: "project-name-cancel") {
                dismiss()
            }
        ) {
            Form {
                TextField(String(localized: "Name"), text: $name, prompt: Text("Project name"))
                    .accessibilityIdentifier("project-name-field")
                if let errorMessage {
                    NoticeLabel(errorMessage, severity: .error)
                        .font(.callout)
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 380, idealWidth: 440)
        .onChange(of: name) { _ in errorMessage = nil }
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func create() {
        do {
            try onCreate(trimmedName)
            dismiss()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
