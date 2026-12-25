//
//  SchemaEditorSheet.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// New Schema and Edit Schema: one grouped form with the fields the mode allows, the grants as a table, and the
// statements it will run once there are any. Only one sheet shows at a time, so the statements are here, not behind
// a second sheet.
struct SchemaEditorSheet: View {
    @Environment(\.dismiss) private var dismiss

    @StateObject var model: SchemaEditorViewModel
    var onCompleted: ((String) -> Void)?

    @State private var selectedGrantees: Set<String> = []

    private var entityName: String {
        PluginManager.shared.schemaEntityName(for: model.databaseType)
    }

    var body: some View {
        DialogScaffold(title, lead: lead) {
            content
        } auxiliary: {
            if model.isApplying {
                StatusLine(String(localized: "Saving…"))
            } else if let count = statementCount {
                Text(count)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        } actions: {
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
                .disabled(model.isApplying)
            Button(primaryTitle) { submit() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .disabled(!model.canApply)
                .accessibilityIdentifier("schema-editor-save")
        }
        .fittedSheet(minWidth: 520, idealWidth: 600, minHeight: 600, idealHeight: 640)
        .interactiveDismissDisabled(model.isApplying)
        .task { await model.load() }
    }

    private var title: String {
        switch model.mode {
        case .create:
            String(format: String(localized: "New %@"), entityName)
        case .edit(let name):
            String(format: String(localized: "Edit %1$@ “%2$@”"), entityName, name)
        }
    }

    // The database the change lands in, named before the form is filled.
    private var lead: String? {
        guard let database = model.database, !database.isEmpty else { return nil }
        return String(format: String(localized: "In database %@"), database)
    }

    @ViewBuilder
    private var content: some View {
        switch model.loadState {
        case .loading:
            StatePane(.loading(PaneState.Loading(
                title: String(format: String(localized: "Loading %@…"), entityName.lowercased())
            )))
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(format: String(localized: "Couldn't Load the %@"), entityName),
                message: message,
                primary: PaneAction(String(localized: "Try Again")) { Task { await model.load() } }
            )))
        case .ready:
            form
        }
    }

    // The whole form, not just the buttons: `apply()` runs the plan built when the button was pressed, so a name typed
    // while the statements ran would create one schema and report another.
    private var form: some View {
        Form {
            generalSection
            if model.supportsPrivileges {
                privilegesSection
            }
            if !model.plannedStatements.isEmpty {
                Section(String(localized: "Statements")) {
                    CodeViewer(
                        model.plannedStatements.joined(separator: ";\n") + ";",
                        databaseType: model.databaseType,
                        layout: .preview(maxLines: 8),
                        accessibilityIdentifier: "schema-editor-statements"
                    )
                }
            }
            if let failure = model.failure {
                Section {
                    NoticeLabel(failure, severity: .error)
                        .textSelection(.enabled)
                }
            }
        }
        .formStyle(.grouped)
        .disabled(model.isApplying)
    }

    private var generalSection: some View {
        Section {
            TextField(String(localized: "Name"), text: $model.name, prompt: Text(String(localized: "Required")))
                .disabled(!model.isNameEditable)
                .accessibilityIdentifier("schema-editor-name")
            if let problem = model.nameProblem, !model.name.isEmpty {
                NoticeLabel(problem.message, severity: .error)
            }
            if model.supportsOwner {
                ownerField
            }
            TextField(String(localized: "Comment"), text: $model.comment, prompt: Text(String(localized: "Optional")))
        }
    }

    // A menu over the server's roles, and a plain field where the engine changes an owner but lists no roles. The
    // database default is a create-time choice only: on an existing schema an empty owner means leave it alone.
    @ViewBuilder
    private var ownerField: some View {
        if model.ownerCandidates.isEmpty {
            TextField(
                String(localized: "Owner"),
                text: $model.owner,
                prompt: Text(String(localized: "Database default"))
            )
        } else {
            Picker(String(localized: "Owner"), selection: $model.owner) {
                if case .create = model.mode {
                    Text(String(localized: "Database default")).tag("")
                    Divider()
                } else if !model.ownerCandidates.contains(model.owner) {
                    Text(model.owner.isEmpty ? String(localized: "Unknown") : model.owner)
                        .tag(model.owner)
                    Divider()
                }
                ForEach(model.ownerCandidates, id: \.self) { role in
                    Text(role).tag(role)
                }
            }
        }
    }

    private var privilegesSection: some View {
        Section(String(localized: "Privileges")) {
            if model.privileges.isEmpty {
                Text(String(localized: "No privileges can be granted on a schema here."))
                    .foregroundStyle(.secondary)
            } else {
                VStack(spacing: 0) {
                    if model.granteeRows.isEmpty {
                        Text(String(localized: "No roles have access yet. Add one with the + button."))
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, minHeight: 60)
                    } else {
                        SchemaPrivilegeTable(model: model, selection: $selectedGrantees)
                            .frame(minHeight: 120, idealHeight: tableHeight)
                    }
                    ListBar {
                        addRoleMenu
                        ListBarSeparator()
                        ListBarButton(
                            label: String(localized: "Remove Role"),
                            systemImage: "minus",
                            help: removeHelp,
                            identifier: "schema-editor-remove-role",
                            action: removeSelected
                        )
                        .disabled(!canRemoveSelection)
                    }
                }
            }
        }
    }

    private var tableHeight: CGFloat {
        let heading: CGFloat = 28
        let row: CGFloat = 24
        return heading + min(CGFloat(model.granteeRows.count), 6) * row + 8
    }

    private var addRoleMenu: some View {
        Menu {
            ForEach(availableGrantees, id: \.self) { grantee in
                Button(grantee.displayName) { model.addGrantee(grantee) }
            }
        } label: {
            Label(String(localized: "Add Role"), systemImage: "plus")
                .labelStyle(.iconOnly)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .frame(width: ListBarMetrics.buttonWidth, height: ListBarMetrics.contentHeight)
        .fixedSize()
        .help(String(localized: "Add Role"))
        .disabled(availableGrantees.isEmpty)
        .accessibilityIdentifier("schema-editor-add-role")
    }

    private var selectedRows: [SchemaGranteeRow] {
        model.granteeRows.filter { selectedGrantees.contains($0.id) }
    }

    private var canRemoveSelection: Bool {
        !selectedRows.isEmpty && selectedRows.allSatisfy { model.canRemoveGrantee($0.grantee) }
    }

    private var removeHelp: String? {
        guard !selectedRows.isEmpty, !canRemoveSelection else { return nil }
        return String(localized: "Another role granted some of this role's privileges, so they can't be revoked here.")
    }

    private func removeSelected() {
        for row in selectedRows {
            model.removeGrantee(row.grantee)
        }
        selectedGrantees = []
    }

    // The all-users group is offered with the real roles, since a schema ACL can name it; it is its own case
    // because a real role can be called PUBLIC.
    private var availableGrantees: [PluginSchemaGrantee] {
        let present = Set(model.granteeRows.map(\.grantee))
        let candidates: [PluginSchemaGrantee] = [.publicGroup] + model.ownerCandidates.map { .role($0) }
        return candidates.filter { !present.contains($0) }
    }

    private var statementCount: String? {
        let count = model.plannedStatements.count
        guard count > 0 else { return nil }
        return count == 1
            ? String(localized: "1 statement")
            : String.localizedStringWithFormat(String(localized: "%lld statements"), Int64(count))
    }

    private var primaryTitle: String {
        switch model.mode {
        case .create: String(format: String(localized: "Create %@"), entityName)
        case .edit: String(localized: "Save")
        }
    }

    private func submit() {
        Task {
            let outcome = await model.apply()
            // Reported on a partial failure too: on an engine with no transactional DDL the rename can land while a
            // later statement fails, and a tab left on the old name points at a schema the server no longer has.
            if outcome.succeeded || outcome.renameCommitted {
                onCompleted?(outcome.committedName)
            }
            guard outcome.succeeded else { return }
            dismiss()
        }
    }
}
