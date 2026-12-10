//
//  LinkedFavoriteMetadataDialog.swift
//  TablePro
//

import SwiftUI
import TableProUtilities

internal struct LinkedFavoriteMetadataDialog: View {
    let favorite: LinkedSQLFavorite
    let connectionId: UUID
    let onSaved: () -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var name: String = ""
    @StateObject private var keywordField = SQLFavoriteKeywordField()
    @State private var fileDescription: String = ""
    @State private var isSaving = false
    @State private var saveError: String?

    @FocusState private var nameFocused: Bool

    private var isValid: Bool {
        SQLFavoriteEditValidation.canSave(
            isNameBlank: !name.contains { !$0.isWhitespace },
            keywordValidation: keywordField.validation
        )
    }

    // Three fields, so labels with colons in columns (design.md, Field style).
    var body: some View {
        DialogScaffold(
            String(localized: "Edit Metadata"),
            lead: favorite.relativePath,
            primary: DialogAction(
                String(localized: "Save"),
                isEnabled: isValid && !isSaving,
                identifier: "linked-metadata-save",
                perform: save
            ),
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            Form {
                TextField(String(localized: "Name:"), text: $name, prompt: Text(String(localized: "Required")))
                    .focused($nameFocused)
                    .accessibilityIdentifier("linked-metadata-name")
                TextField(
                    String(localized: "Description:"),
                    text: $fileDescription,
                    prompt: Text(String(localized: "Optional")),
                    axis: .vertical
                )
                .lineLimit(2...4)
                TextField(String(localized: "Keyword:"), text: $keywordField.keyword, prompt: Text(String(localized: "Optional")))
                    .onChange(of: keywordField.keyword) { _ in
                        revalidateKeyword()
                    }
                if let message = keywordField.validation.displayText {
                    LabeledContent("") {
                        NoticeLabel(message, severity: keywordField.validation.isWarning ? .warning : .error)
                            .font(.callout)
                    }
                }
                if let saveError {
                    LabeledContent("") {
                        NoticeLabel(saveError, severity: .error)
                            .font(.callout)
                    }
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 420, idealWidth: 480)
        .onAppear {
            name = favorite.name
            keywordField.keyword = favorite.keyword ?? ""
            fileDescription = favorite.fileDescription ?? ""
            nameFocused = true
        }
    }

    private func revalidateKeyword() {
        Task {
            await keywordField.validate(connectionId: connectionId, excludingFavoriteId: nil)
        }
    }

    private func save() {
        isSaving = true
        let trimmedName = name.trimmingCharacters(in: .whitespaces)
        let trimmedKeyword = keywordField.trimmedKeyword
        let trimmedDescription = fileDescription.trimmingCharacters(in: .whitespaces)

        let metadata = SQLFrontmatter.Metadata(
            name: trimmedName.isEmpty ? nil : trimmedName,
            keyword: trimmedKeyword.isEmpty ? nil : trimmedKeyword,
            description: trimmedDescription.isEmpty ? nil : trimmedDescription
        )

        Task { @MainActor in
            do {
                try LinkedSQLFavoriteWriter.writeMetadata(metadata, to: favorite.fileURL)
                SQLFolderWatcher.shared.reload()
                onSaved()
                dismiss()
            } catch LinkedSQLFavoriteWriter.WriteError.encodingMismatch(let encoding) {
                isSaving = false
                saveError = String(format: String(localized: "File encoding (%@) cannot represent these characters. Convert the file to UTF-8 to save."), encoding.displayName)
            } catch LinkedSQLFavoriteWriter.WriteError.readFailed {
                isSaving = false
                saveError = String(localized: "Could not read the file. It may have been deleted or moved.")
            } catch {
                isSaving = false
                saveError = String(localized: "Could not write to file. Check that the file is writable.")
            }
        }
    }
}
