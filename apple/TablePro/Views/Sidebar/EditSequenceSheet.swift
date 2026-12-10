//
//  EditSequenceSheet.swift
//  TablePro
//

import os
import SwiftUI
import TableProPluginKit

// Saves at once, as it always has: a sequence's settings are not a staged schema edit.
struct EditSequenceSheet: View {
    private static let logger = Logger(subsystem: "com.TablePro", category: "EditSequenceSheet")

    private enum Phase: Equatable {
        case loading
        case editing(PluginSequenceDetails)
        case saving(PluginSequenceDetails)
        case loadFailed(String)
    }

    @Environment(\.dismiss) private var dismiss

    let target: DatabaseObjectTarget
    let connection: DatabaseConnection

    @State private var phase: Phase = .loading
    @State private var draft: SequenceSettingsDraft?
    @State private var saveError: String?

    var body: some View {
        DialogScaffold(
            String(localized: "Edit Sequence"),
            lead: target.qualifiedName,
            primary: DialogAction(
                String(localized: "Save Sequence"),
                isEnabled: !isSaving && hasChanges && statement != nil,
                identifier: "edit-sequence-save"
            ) { Task { await save() } },
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            content
        }
        .fittedSheet(minWidth: 440, idealWidth: 520, minHeight: 540, idealHeight: 580)
        .task { await load() }
    }

    private var details: PluginSequenceDetails? {
        switch phase {
        case .editing(let details), .saving(let details): details
        case .loading, .loadFailed: nil
        }
    }

    private var isSaving: Bool {
        if case .saving = phase { return true }
        return false
    }

    private var hasChanges: Bool {
        guard case .success(let settings) = draft?.settings else { return false }
        return settings != details?.settings
    }

    private var statement: String? {
        guard let details, case .success(let settings) = draft?.settings,
              let driver = DatabaseManager.shared.driver(for: connection.id)
        else { return nil }
        return driver.alterSequenceStatement(for: details, settings: settings)
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Reading the Sequence…"))))
                .frame(minHeight: 160)
        case .loadFailed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Sequence"),
                message: message,
                primary: PaneAction(String(localized: "Try Again")) { Task { await load() } }
            )))
            .frame(minHeight: 160)
        case .editing(let details), .saving(let details):
            form(details)
        }
    }

    private func form(_ details: PluginSequenceDetails) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    if let dataType = details.dataType {
                        LabeledContent(String(localized: "Data Type"), value: dataType)
                    }
                    if let start = details.startValue {
                        LabeledContent(String(localized: "Start"), value: String(start))
                    }
                    LabeledContent(
                        String(localized: "Next Value"),
                        value: details.nextValue.map { String($0) } ?? String(localized: "Unknown")
                    )
                    if let owner = SequenceSheetHeader.owner(of: details) {
                        LabeledContent(String(localized: "Owned By"), value: owner)
                    }
                }
                if draft != nil {
                    Section {
                        TextField(String(localized: "Increment"), text: field(\.increment), prompt: Text(verbatim: "1"))
                        TextField(String(localized: "Minimum"), text: field(\.minValue), prompt: Text(String(localized: "Required")))
                        TextField(String(localized: "Maximum"), text: field(\.maxValue), prompt: Text(String(localized: "Required")))
                        TextField(String(localized: "Cache"), text: field(\.cacheSize), prompt: Text(verbatim: "1"))
                        Toggle(String(localized: "Cycle"), isOn: cycles)
                        if let message = problem ?? saveError {
                            NoticeLabel(message, severity: .error)
                                .textSelection(.enabled)
                        }
                    }
                } else {
                    Section {
                        Text("This sequence's settings couldn't be read, so they can't be changed here.")
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .formStyle(.grouped)
            if hasChanges, let statement {
                CodeViewer(
                    statement,
                    databaseType: connection.type,
                    layout: .preview(maxLines: 6),
                    accessibilityIdentifier: "edit-sequence-preview"
                )
                .padding(.horizontal)
            }
        }
        .disabled(isSaving)
    }

    private var problem: String? {
        guard case .failure(let problem) = draft?.settings else { return nil }
        return problem.message
    }

    private func field(_ keyPath: WritableKeyPath<SequenceSettingsDraft, String>) -> Binding<String> {
        Binding(
            get: { draft?[keyPath: keyPath] ?? "" },
            set: { draft?[keyPath: keyPath] = $0 }
        )
    }

    private var cycles: Binding<Bool> {
        Binding(
            get: { draft?.cycles ?? false },
            set: { draft?.cycles = $0 }
        )
    }

    private func load() async {
        phase = .loading
        do {
            let details = try await SequenceEditing.details(of: target)
            draft = details.settings.map(SequenceSettingsDraft.init)
            phase = .editing(details)
        } catch {
            Self.logger.error("Failed to read sequence: \(error.publicLogShape, privacy: .public)")
            phase = .loadFailed(error.localizedDescription)
        }
    }

    private func save() async {
        guard let details, case .success(let settings) = draft?.settings else { return }
        phase = .saving(details)
        saveError = nil
        do {
            try await SequenceEditing.alter(details, to: settings, target: target, connection: connection)
            dismiss()
        } catch {
            saveError = GatedOperationFailure(error).message
            phase = .editing(details)
        }
    }
}
