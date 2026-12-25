//
//  CreateTableView.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// A Create Table tab: the Structure view in create mode. The name sits on top, the definitions below one item per
// kind with the statement they compose, and Create Table in the bar under them as in the toolbar and Command-S. The
// table options are in the inspector.
struct CreateTableView: View {
    @ObservedObject var draft: CreateTableDraft
    let coordinator: MainContentCoordinator?

    private static let compositionPause: Duration = .milliseconds(150)

    var body: some View {
        VStack(spacing: 0) {
            if draft.hasResolvedForm {
                CreateTableNameHeader(draft: draft)
                Divider()
                paneBar
                Divider()
                paneContent
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                // Under the grid, so the list growing and shrinking as the draft changes never moves a row under the pointer.
                CreateTableIssueList(draft: draft)
                Divider()
                createBar
            } else {
                Color.clear
            }
        }
        .navigationTitle(String(localized: "Create Table"))
        .onAppear {
            draft.prepare(coordinator: coordinator)
            publishReadiness()
        }
        .onDisappear {
            // Guarded: the outgoing view's onDisappear can land after the incoming one's onAppear.
            if let active = coordinator?.activeCreateTableDraft, active !== draft { return }
            coordinator?.toolbarState.hasCreateTablePending = false
        }
        .onChange(of: draft.isReadyToCreate) { _ in publishReadiness() }
        .onChange(of: draft.holdsWork) { _ in coordinator?.refreshUnsavedIndicator() }
        .task(id: draft.scope) { await draft.loadTableOptions() }
        .task(id: draft.compositionKey) { await recomposeAfterPause() }
    }

    private func publishReadiness() {
        coordinator?.toolbarState.hasCreateTablePending = draft.isReadyToCreate
    }

    private func recomposeAfterPause() async {
        try? await Task.sleep(for: Self.compositionPause)
        guard !Task.isCancelled else { return }
        await draft.recompose()
    }

    // MARK: - Panes

    private var paneBar: some View {
        PaneTabBar(
            title: String(localized: "Structure"),
            selection: paneSelection,
            identifier: "create-table-tabs"
        ) {
            ForEach(draft.availablePanes, id: \.self) { pane in
                Text(title(of: pane)).tag(pane)
            }
        }
    }

    // An open cell edit lands before the pane changes, so the DDL includes it.
    private var paneSelection: Binding<CreateTablePane> {
        Binding(
            get: { draft.pane },
            set: { pane in
                draft.commitOpenEdits()
                draft.pane = pane
            }
        )
    }

    private func title(of pane: CreateTablePane) -> String {
        switch pane {
        case .section(let section): StructurePane(section).displayName
        case .form: String(localized: "Form")
        case .ddl: "DDL"
        }
    }

    @ViewBuilder
    private var paneContent: some View {
        switch draft.pane {
        case .section(let section):
            StructureDefinitionPage(section: section, editor: draft.editor, loadState: StructureLoadState())
        case .form:
            CreateTableFormView(draft: draft)
        case .ddl:
            ddlPane
        }
    }

    // Create Table is the one commit here, so the bar carries it beside the toolbar's.
    private var createBar: some View {
        PendingChangesBar(
            summary: PendingChangeSummary(),
            message: draft.form == nil ? draft.definitionSummary : String(localized: "New table"),
            verb: .createTable,
            isCommitting: draft.isCreating,
            canCommit: draft.isReadyToCreate,
            onReview: coordinator.map { coordinator in { draft.previewSQL(coordinator: coordinator) } },
            onCommit: {
                guard let coordinator else { return }
                draft.create(coordinator: coordinator)
            }
        )
    }

    @ViewBuilder
    private var ddlPane: some View {
        if let preview = draft.formPreview {
            CreateTableFormPreview(preview: preview, databaseType: draft.connection.type)
        } else if let composed = draft.composed {
            if composed.statements.isEmpty {
                CreateTableSQLPreviewStandIn(content: .message(composed.issues.first?.qualifiedMessage))
            } else {
                CodeViewer(
                    composed.preview,
                    databaseType: draft.connection.type,
                    layout: .source,
                    accessibilityIdentifier: "create-table-sql"
                )
            }
        } else if let failure = draft.compositionFailure {
            CreateTableSQLPreviewStandIn(content: .failed(failure)) {
                Task { await draft.recompose() }
            }
        } else {
            let plan = draft.plan()
            CreateTableSQLPreviewStandIn(
                content: plan.definition == nil ? .message(plan.issues.first?.qualifiedMessage) : .composing
            )
        }
    }
}

// The table's name and where it goes.
struct CreateTableNameHeader: View {
    @ObservedObject var draft: CreateTableDraft
    @FocusState private var isNameFocused: Bool

    var body: some View {
        HStack(spacing: 8) {
            Text("Table Name:")
            TextField(String(localized: "Table Name"), text: $draft.tableName, prompt: Text("Required"))
                .textFieldStyle(.roundedBorder)
                .autocorrectionDisabled(true)
                .frame(maxWidth: 300)
                .focused($isNameFocused)
                .accessibilityIdentifier("create-table-name")
            if let destination {
                Text(destination)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .accessibilityIdentifier("create-table-destination")
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .onAppear {
            if draft.claimNameFocus() {
                isNameFocused = true
            }
        }
    }

    // Where the table goes: the tab's schema, or its database where the engine has no schemas.
    private var destination: String? {
        if let schema = draft.scope?.schema, !schema.isEmpty {
            return String(format: String(localized: "Schema: %@"), schema)
        }
        let database = draft.scope?.database ?? draft.connection.database
        return database.isEmpty ? nil : String(format: String(localized: "Database: %@"), database)
    }
}

// What still stands between the draft and Create Table, above the bar that creates it. An issue that names a row
// reveals it.
struct CreateTableIssueList: View {
    @ObservedObject var draft: CreateTableDraft

    private struct Row: Identifiable {
        let id: String
        let message: String
        let reveal: (() -> Void)?
    }

    var body: some View {
        let issueRows = rows
        if !issueRows.isEmpty {
            Divider()
            VStack(alignment: .leading, spacing: 4) {
                ForEach(issueRows.prefix(Self.shownIssueCount)) { row in
                    issueRow(row)
                }
                if issueRows.count > Self.shownIssueCount {
                    Text(Self.moreIssuesText(issueRows.count - Self.shownIssueCount))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("create-table-validation")
        }
    }

    // A long list would push the grid off the window; fixing one brings up the next.
    static let shownIssueCount = 3

    // Explicit keys: `String(localized:)` ignores inflection markup in a string built in code.
    static func moreIssuesText(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 more issue")
            : String(format: String(localized: "%lld more issues"), Int64(count))
    }

    private func issueRow(_ row: Row) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            if let reveal = row.reveal {
                Button(row.message, action: reveal)
                    .buttonStyle(.link)
            } else {
                Text(row.message)
                    .foregroundStyle(.secondary)
            }
        }
        .font(.callout)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var rows: [Row] {
        if let form = draft.form {
            let messages = [form.submissionError?.message].compactMap { $0 }
                + form.issues(tableName: draft.tableName).map(\.qualifiedMessage)
            return messages.enumerated().map { Row(id: "\($0.offset)", message: $0.element, reveal: nil) }
        }
        return draft.issues.enumerated().map { offset, issue in
            Row(
                id: "\(offset)-\(issue.id)",
                message: issue.row == nil ? issue.message : issue.qualifiedMessage,
                reveal: draft.entityID(for: issue) == nil ? nil : { draft.reveal(issue) }
            )
        }
    }
}

// Where the statement would be: what the draft still needs, the statement on its way, or why there is none.
internal struct CreateTableSQLPreviewStandIn: View {
    internal enum Content: Equatable {
        case message(String?)
        case composing
        case failed(String)
    }

    internal let content: Content
    internal var onRetry: (@MainActor () -> Void)?

    internal var body: some View {
        StatePane(state)
            .valueStandInBackground()
    }

    internal var state: PaneState {
        switch content {
        case .message(let message):
            .empty(PaneState.Empty(
                title: String(localized: "No SQL Yet"),
                message: message ?? String(localized: "Add columns to see the CREATE TABLE statement"),
                systemImage: "doc.plaintext"
            ))
        case .composing:
            .loading(PaneState.Loading(title: String(localized: "Preparing the SQL…")))
        case .failed(let message):
            .failed(PaneState.Failure(
                title: String(localized: "Couldn't Preview the SQL"),
                message: message,
                primary: onRetry.map {
                    PaneAction(String(localized: "Try Again"), identifier: "create-table-sql-retry", perform: $0)
                }
            ))
        }
    }
}
