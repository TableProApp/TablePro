//
//  CreateUserTypeSheet.swift
//  TablePro
//

import os
import SwiftUI
import TableProPluginKit

// Creates an enum, a composite or a domain in the schema the Types section belongs to; the statement shows before
// Create Type, and the execution gate confirms it as usual.
struct CreateUserTypeSheet: View {
    private static let logger = Logger(subsystem: "com.TablePro", category: "CreateUserTypeSheet")
    private static let kindOrder: [UserDefinedTypeInfo.Kind] = [.enumeration, .composite, .domain]

    @Environment(\.dismiss) private var dismiss

    let connection: DatabaseConnection
    let database: String
    let schema: String?
    let onCreated: (PluginUserDefinedTypeDefinition) -> Void

    @State private var draft: UserTypeCreationDraft
    @State private var isCreating = false
    @State private var failure: String?

    init(
        connection: DatabaseConnection,
        database: String,
        schema: String?,
        onCreated: @escaping (PluginUserDefinedTypeDefinition) -> Void
    ) {
        self.connection = connection
        self.database = database
        self.schema = schema
        self.onCreated = onCreated
        let kinds = Self.creatableKinds(for: connection.id)
        _draft = State(initialValue: UserTypeCreationDraft(kind: kinds.first ?? .enumeration, schema: schema))
    }

    private static func creatableKinds(for connectionId: UUID) -> [UserDefinedTypeInfo.Kind] {
        let support = DatabaseObjectToolEligibility.Support.of(DatabaseManager.shared.driver(for: connectionId))
        return kindOrder.filter { support.creatableTypeKinds.contains($0) }
    }

    private var kinds: [UserDefinedTypeInfo.Kind] { Self.creatableKinds(for: connection.id) }

    // Shown once the draft is complete, so the sheet never shows a statement the server would refuse.
    private var statements: [String] {
        guard draft.problems.isEmpty,
              let definition = draft.definition,
              let driver = DatabaseManager.shared.driver(for: connection.id)
        else { return [] }
        return driver.createUserDefinedTypeStatements(definition) ?? []
    }

    var body: some View {
        DialogScaffold(String(localized: "New Type"), lead: lead) {
            Form {
                Section {
                    Picker(String(localized: "Kind"), selection: $draft.kind) {
                        ForEach(kinds, id: \.self) { kind in
                            Text(kind.displayName).tag(kind)
                        }
                    }
                    .accessibilityIdentifier("new-type-kind")
                    TextField(String(localized: "Name"), text: $draft.name, prompt: Text(String(localized: "Required")))
                        .accessibilityIdentifier("new-type-name")
                }
                members
                Section {
                    TextField(
                        String(localized: "Comment"),
                        text: $draft.comment,
                        prompt: Text(String(localized: "Optional")),
                        axis: .vertical
                    )
                    .lineLimit(1...3)
                }
                if !statements.isEmpty {
                    Section(String(localized: "Statement")) {
                        CodeViewer(
                            statements.joined(separator: ";\n\n") + ";",
                            databaseType: connection.type,
                            layout: .preview(maxLines: 10),
                            accessibilityIdentifier: "new-type-statement"
                        )
                    }
                }
            }
            .formStyle(.grouped)
            .disabled(isCreating)
        } auxiliary: {
            if let failure {
                NoticeLabel(failure, severity: .error)
                    .font(.callout)
                    .lineLimit(3)
                    .textSelection(.enabled)
            } else if isCreating {
                StatusLine(String(localized: "Creating…"))
            } else if let message = draft.problems.first {
                Text(message)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(3)
            }
        } actions: {
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Create Type")) {
                Task { await create() }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(isCreating || !draft.problems.isEmpty || statements.isEmpty)
            .accessibilityIdentifier("new-type-create")
        }
        .fittedSheet(minWidth: 480, idealWidth: 560, minHeight: 440, idealHeight: 600)
        .onChange(of: draft) { _ in failure = nil }
    }

    private var lead: String? {
        guard let schema, !schema.isEmpty else { return nil }
        return String(format: String(localized: "In schema %@"), schema)
    }

    @ViewBuilder
    private var members: some View {
        switch draft.kind {
        case .enumeration:
            Section(String(localized: "Labels")) {
                ForEach(draft.labels) { label in
                    rowWithRemove(remove: { draft.labels.removeAll { $0.id == label.id } }) {
                        TextField(String(localized: "Label"), text: binding(\.labels, label.id, \.name), prompt: Text(String(localized: "Label")))
                            .labelsHidden()
                    }
                }
                addButton(String(localized: "Add Label")) { draft.labels.append(.init()) }
            }
        case .composite:
            Section(String(localized: "Fields")) {
                ForEach(draft.fields) { field in
                    rowWithRemove(remove: { draft.fields.removeAll { $0.id == field.id } }) {
                        TextField(String(localized: "Name"), text: binding(\.fields, field.id, \.name), prompt: Text("Name"))
                            .labelsHidden()
                        TypeField(
                            label: String(localized: "Type"),
                            text: binding(\.fields, field.id, \.type),
                            identifier: "new-type-field-type",
                            databaseType: connection.type,
                            scope: scope,
                            prompt: String(localized: "Type")
                        )
                    }
                }
                addButton(String(localized: "Add Field")) { draft.fields.append(.init()) }
            }
        case .domain:
            Section(String(localized: "Domain")) {
                LabeledContent(String(localized: "Base Type")) {
                    TypeField(
                        label: String(localized: "Base Type"),
                        text: $draft.baseType,
                        identifier: "new-type-base-type",
                        databaseType: connection.type,
                        scope: scope,
                        prompt: "integer"
                    )
                    .multilineTextAlignment(.trailing)
                }
                TextField(String(localized: "Default"), text: $draft.defaultValue, prompt: Text(String(localized: "Optional")))
                Toggle(String(localized: "Not Null"), isOn: $draft.isNotNull)
            }
            Section(String(localized: "Checks")) {
                ForEach(draft.checks) { check in
                    rowWithRemove(remove: { draft.checks.removeAll { $0.id == check.id } }) {
                        TextField(String(localized: "Name"), text: binding(\.checks, check.id, \.name), prompt: Text("Name"))
                            .labelsHidden()
                        TextField(
                            String(localized: "Expression"),
                            text: binding(\.checks, check.id, \.expression),
                            prompt: Text(verbatim: "VALUE > 0")
                        )
                        .labelsHidden()
                        .font(.body.monospaced())
                    }
                }
                addButton(String(localized: "Add Check")) { draft.checks.append(.init()) }
            }
        default:
            EmptyView()
        }
    }

    // Looked up by id on every read and write: a row removed while its field holds focus must not write into
    // whichever row took its index.
    private func binding<Row: Identifiable>(
        _ rows: WritableKeyPath<UserTypeCreationDraft, [Row]>,
        _ id: Row.ID,
        _ member: WritableKeyPath<Row, String>
    ) -> Binding<String> {
        Binding(
            get: { draft[keyPath: rows].first { $0.id == id }?[keyPath: member] ?? "" },
            set: { value in
                guard let index = draft[keyPath: rows].firstIndex(where: { $0.id == id }) else { return }
                draft[keyPath: rows][index][keyPath: member] = value
            }
        )
    }

    private func rowWithRemove<Content: View>(
        remove: @escaping () -> Void,
        @ViewBuilder content: () -> Content
    ) -> some View {
        HStack(spacing: 8) {
            content()
            Button(action: remove) {
                Image(systemName: "minus.circle.fill")
                    .foregroundStyle(.secondary)
                    .iconControlArea()
            }
            .buttonStyle(.borderless)
            .help(String(localized: "Remove"))
            .accessibilityLabel(String(localized: "Remove"))
        }
    }

    private func addButton(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: "plus")
        }
        .buttonStyle(.borderless)
    }

    private var scope: DatabaseScope {
        DatabaseScope(connectionId: connection.id, database: database, schema: schema)
    }

    private func create() async {
        guard let definition = draft.definition else { return }
        isCreating = true
        failure = nil
        defer { isCreating = false }
        do {
            try await UserTypeCreation.create(definition, in: scope, connection: connection)
            dismiss()
            onCreated(definition)
        } catch {
            let outcome = GatedOperationFailure(error)
            if outcome.reportsFailure {
                Self.logger.error("Create Type failed: \(error.publicLogShape, privacy: .public)")
            }
            failure = outcome.message
        }
    }
}
