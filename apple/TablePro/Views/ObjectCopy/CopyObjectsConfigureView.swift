//
//  CopyObjectsConfigureView.swift
//  TablePro
//
//  The first step: what the copy carries, where it goes, and which objects.
//

import SwiftUI
import TableProPluginKit

internal struct CopyObjectsConfigureView: View {
    @ObservedObject internal var session: ObjectCopySession
    @ObservedObject internal var transfer: TableTransferSession
    @Binding internal var isChoosingTarget: Bool

    internal var body: some View {
        HStack(spacing: 0) {
            // Duplicating a database adds every option its engine's CREATE DATABASE takes, so the settings scroll.
            // No leading padding: the column lines up with the sheet's title.
            ScrollView {
                settings
                    .padding(.vertical)
                    .padding(.trailing, 20)
            }
            .frame(width: 340)
            Divider()
            Group {
                if session.copiesRowsOnly {
                    TableTransferListView(transfer: transfer)
                } else {
                    CopyObjectsListView(session: session)
                }
            }
            .frame(maxWidth: .infinity)
        }
        .frame(maxHeight: .infinity)
    }

    // MARK: - Settings

    private var settings: some View {
        VStack(alignment: .leading, spacing: 16) {
            ChoiceTiles(
                label: String(localized: "Copy"),
                tiles: session.choices.map { Self.tile(for: $0) },
                selection: $session.choice
            )
            .accessibilityIdentifier("copy-objects-content")
            if session.suggestsRowsOnly {
                NoticeLabel(
                    String(localized: "Only rows can be copied to this target. Choose Rows only, into existing tables."),
                    severity: .info
                )
                .font(.callout)
            }
            Form {
                destinationFields
                if session.copiesRowsOnly {
                    transferFields
                } else {
                    existingFields
                    errorHandlingField
                }
            }
            .formStyle(.columns)
        }
        // A menu is as wide as its longest item, which in some languages is wider than the column.
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
    }

    private static func tile(for choice: ObjectCopyChoice) -> ChoiceTile<ObjectCopyChoice> {
        switch choice {
        case .objects(let content):
            return ChoiceTile(
                value: choice,
                symbol: symbol(for: content),
                title: content.displayName,
                detail: detail(for: content),
                identifier: "copy-objects-content-\(content.rawValue)"
            )
        case .rowsIntoExistingTables:
            return ChoiceTile(
                value: choice,
                symbol: "arrow.right.to.line",
                title: String(localized: "Rows only, into existing tables"),
                detail: String(localized: "Works between different kinds of database. The tables must be there already."),
                identifier: "copy-objects-content-rows"
            )
        }
    }

    private static func symbol(for content: ObjectCopyContent) -> String {
        switch content {
        case .structure: return "square.dashed"
        case .data: return "list.bullet.rectangle"
        case .structureAndData: return "tablecells"
        }
    }

    private static func detail(for content: ObjectCopyContent) -> String {
        switch content {
        case .structure: return String(localized: "Creates each object, with no rows.")
        case .data: return String(localized: "Copies the rows of each table with SQL you can review first.")
        case .structureAndData: return String(localized: "Creates each object, then copies its rows.")
        }
    }

    @ViewBuilder
    private var destinationFields: some View {
        switch session.mode {
        case .copyTo:
            LabeledContent(String(localized: "Copy to:")) {
                VStack(alignment: .leading, spacing: 6) {
                    if let target = session.target {
                        Text(target.qualifiedDescription)
                            .lineLimit(2)
                            .truncationMode(.middle)
                            .help(target.fullDescription)
                    }
                    Button(session.target == nil
                        ? String(localized: "Choose Target…")
                        : String(localized: "Change Target…")) {
                        isChoosingTarget = true
                    }
                    .accessibilityIdentifier("copy-objects-target")
                    .popover(isPresented: $isChoosingTarget, arrowEdge: .bottom) {
                        DatabaseEndpointPicker(
                            side: .target,
                            current: session.target,
                            onPick: { session.target = $0 },
                            dismiss: { isChoosingTarget = false }
                        )
                    }
                }
            }
        case .duplicateDatabase:
            TextField(String(localized: "New database:"), text: $session.newDatabaseName)
                .accessibilityIdentifier("copy-objects-new-database-name")
            if let spec = session.createDatabaseForm {
                CreateDatabaseOptionsView(spec: spec, values: $session.newDatabaseValues, colonLabels: true)
            }
        }
    }

    @ViewBuilder
    private var existingFields: some View {
        Picker(String(localized: "If it exists:"), selection: $session.existingPolicy) {
            ForEach(ObjectCopyExistingPolicy.allCases, id: \.self) { policy in
                Text(policy.displayName).tag(policy)
            }
        }
        .pickerStyle(.menu)
        .accessibilityIdentifier("copy-objects-existing-policy")
        Text(existingPolicyExplanation)
            .font(.callout)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            .frame(minWidth: 0, idealWidth: 160, maxWidth: .infinity, alignment: .leading)
        if session.existingPolicy == .appendData, session.content.includesData {
            Toggle(String(localized: "Delete existing rows first"), isOn: $session.emptiesExistingTables)
                .toggleStyle(.checkbox)
                .accessibilityIdentifier("copy-objects-empties-existing")
        }
    }

    private var existingPolicyExplanation: String {
        switch session.existingPolicy {
        case .skip:
            return String(localized: "The target keeps what it has and the object is left out.")
        case .replace:
            return session.content.includesStructure
                ? String(localized: "The target's object is dropped and built again from the source.")
                : String(localized: "The target's rows are removed before the source's are written.")
        case .appendData:
            if session.emptiesExistingTables, session.content.includesData {
                return String(localized: "The target keeps its structure, its rows are deleted, and the source's rows are written.")
            }
            return String(localized: "The target keeps its structure and its rows, and the source's rows are added. Pair the columns by hand in the next step.")
        }
    }

    private var errorHandlingField: some View {
        Picker(String(localized: "On error:"), selection: $session.errorHandling) {
            Text("Stop and roll back").tag(ImportErrorHandling.stopAndRollback)
            Text("Stop and keep what ran").tag(ImportErrorHandling.stopAndCommit)
            Text("Skip and continue").tag(ImportErrorHandling.skipAndContinue)
        }
        .pickerStyle(.menu)
        .accessibilityIdentifier("copy-objects-error-handling")
    }

    // One run reads one schema, so a source that spans several says which.
    @ViewBuilder
    private var transferFields: some View {
        if transfer.sourceSchemas.count > 1 {
            Picker(String(localized: "From schema:"), selection: sourceSchema) {
                ForEach(transfer.sourceSchemas, id: \.self) { schema in
                    Text(schema).tag(schema)
                }
            }
            .pickerStyle(.menu)
            .accessibilityIdentifier("copy-rows-schema")
            Text("Rows are copied from one schema at a time.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(minWidth: 0, idealWidth: 160, maxWidth: .infinity, alignment: .leading)
        }
        Toggle(String(localized: "Delete existing rows first"), isOn: $transfer.deletesExistingRows)
            .toggleStyle(.checkbox)
            .accessibilityIdentifier("copy-rows-empties-existing")
        Toggle(String(localized: "Wrap each table in a transaction"), isOn: $transfer.wrapsEachTable)
            .toggleStyle(.checkbox)
            .accessibilityIdentifier("copy-rows-transaction")
    }

    private var sourceSchema: Binding<String> {
        Binding(
            get: { transfer.sourceSchema ?? "" },
            set: { schema in
                guard schema != transfer.sourceSchema else { return }
                transfer.chooseSourceSchema(schema)
                Task { await transfer.loadTables() }
            }
        )
    }
}
