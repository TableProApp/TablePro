//
//  SaveFilterSheet.swift
//  TablePro
//

import SwiftUI

internal struct SaveFilterSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var typedName = ""
    @State private var errorMessage: String?

    // Throwing, so a failed write shows here and the typed name stays.
    let onSave: @MainActor (String) throws -> Void

    var body: some View {
        DialogScaffold(
            String(localized: "Save Filter"),
            lead: String(localized: "Use it on any table, from the filter bar's menu."),
            primary: DialogAction(
                String(localized: "Save"),
                isEnabled: Self.filterName(from: typedName) != nil,
                identifier: "save-filter-confirm",
                perform: save
            ),
            cancel: DialogAction(String(localized: "Cancel"), identifier: "save-filter-cancel") {
                dismiss()
            }
        ) {
            Form {
                TextField(String(localized: "Name:"), text: $typedName, prompt: Text(String(localized: "Required")))
                    .autocorrectionDisabled(true)
                    .accessibilityIdentifier("save-filter-name")
                if let errorMessage {
                    NoticeLabel(errorMessage, severity: .error)
                        .font(.callout)
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 380, idealWidth: 420)
        .onChange(of: typedName) { _ in errorMessage = nil }
    }

    // Nil until there is a name to save under.
    static func filterName(from typed: String) -> String? {
        let trimmed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private func save() {
        guard let name = Self.filterName(from: typedName) else { return }
        do {
            try onSave(name)
            dismiss()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
