//
//  SetSequenceValueSheet.swift
//  TablePro
//

import os
import SwiftUI
import TableProPluginKit

struct SetSequenceValueSheet: View {
    private static let logger = Logger(subsystem: "com.TablePro", category: "SetSequenceValueSheet")

    private enum Phase: Equatable {
        case loading
        case editing(PluginSequenceDetails)
        case saving(PluginSequenceDetails)
        case loadFailed(String)
    }

    enum Source: Hashable {
        case ownedColumn
        case value
    }

    @Environment(\.dismiss) private var dismiss

    let target: DatabaseObjectTarget
    let connection: DatabaseConnection

    @State private var phase: Phase = .loading
    @State private var source: Source = .value
    @State private var valueText = ""
    @State private var saveError: String?

    var body: some View {
        DialogScaffold(
            String(localized: "Set Next Value"),
            lead: lead,
            primary: DialogAction(
                String(localized: "Set Next Value"),
                isEnabled: !isSaving && statement != nil,
                identifier: "sequence-next-value-save"
            ) { Task { await save() } },
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            content
        }
        .fittedSheet(minWidth: 440, idealWidth: 520, minHeight: 440, idealHeight: 480)
        .task { await load() }
    }

    private var lead: String {
        guard let details, let owner = SequenceSheetHeader.owner(of: details) else { return target.qualifiedName }
        return String(format: String(localized: "%1$@, owned by %2$@"), target.qualifiedName, owner)
    }

    private var details: PluginSequenceDetails? {
        switch phase {
        case .editing(let details), .saving(let details): details
        case .loading, .loadFailed: nil
        }
    }

    private var nextValue: PluginSequenceNextValue? {
        switch source {
        case .ownedColumn: return .afterOwnedColumn
        case .value: return SequenceSettingsDraft.number(valueText).map { .value($0) }
        }
    }

    private var statement: String? {
        guard let details, let nextValue,
              let driver = DatabaseManager.shared.driver(for: connection.id)
        else { return nil }
        return driver.sequenceNextValueStatement(for: details, nextValue: nextValue)
    }

    private var isSaving: Bool {
        if case .saving = phase { return true }
        return false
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
        VStack(alignment: .leading, spacing: 12) {
            if let owner = SequenceSheetHeader.owner(of: details) {
                ChoiceTiles(
                    label: String(localized: "Next Value"),
                    tiles: Self.tiles(owner: owner),
                    selection: $source
                )
            }
            Form {
                LabeledContent(String(localized: "Current value:")) {
                    Text(details.nextValue.map { String($0) } ?? String(localized: "Unknown"))
                        .monospacedDigit()
                        .textSelection(.enabled)
                }
                TextField(String(localized: "Next value:"), text: $valueText, prompt: Text(verbatim: "1000"))
                    .disabled(source != .value)
                    .accessibilityIdentifier("sequence-next-value")
            }
            .formStyle(.columns)
            if let saveError {
                NoticeLabel(saveError, severity: .error)
                    .textSelection(.enabled)
            }
            CodeViewer(
                statement ?? "",
                databaseType: connection.type,
                layout: .preview(maxLines: 8),
                accessibilityIdentifier: "sequence-next-value-preview"
            )
        }
        .disabled(isSaving)
    }

    static func tiles(owner: String) -> [ChoiceTile<Source>] {
        [
            ChoiceTile(
                value: .ownedColumn,
                symbol: "arrow.up.to.line",
                title: String(localized: "After the Highest Value"),
                detail: String(format: String(localized: "Continues after the largest value already in %@."), owner),
                identifier: "sequence-next-after-highest"
            ),
            ChoiceTile(
                value: .value,
                symbol: "number",
                title: String(localized: "A Specific Value"),
                detail: String(localized: "Starts from the number you type."),
                identifier: "sequence-next-specific"
            ),
        ]
    }

    private func load() async {
        phase = .loading
        do {
            let details = try await SequenceEditing.details(of: target)
            source = details.ownedByColumn == nil ? .value : .ownedColumn
            valueText = details.nextValue.map { String($0) } ?? ""
            phase = .editing(details)
        } catch {
            Self.logger.error("Failed to read sequence: \(error.publicLogShape, privacy: .public)")
            phase = .loadFailed(error.localizedDescription)
        }
    }

    private func save() async {
        guard let details, let nextValue else { return }
        phase = .saving(details)
        saveError = nil
        do {
            try await SequenceEditing.setNextValue(nextValue, of: details, target: target, connection: connection)
            dismiss()
        } catch {
            saveError = GatedOperationFailure(error).message
            phase = .editing(details)
        }
    }
}

enum SequenceSheetHeader {
    static func owner(of details: PluginSequenceDetails) -> String? {
        guard let table = details.ownedByTable, let column = details.ownedByColumn else { return nil }
        return "\(table).\(column)"
    }
}
