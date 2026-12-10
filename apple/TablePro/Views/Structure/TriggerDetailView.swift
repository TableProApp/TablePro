//
//  TriggerDetailView.swift
//  TablePro
//

import Combine
import SwiftUI
import TableProPluginKit
import TableProUtilities

@MainActor
final class TriggerInspectorState: ObservableObject {
    @Published var searchText = ""
    @Published var sortState = TriggerListColumns.defaultSort
    @Published var selectedIDs: Set<TriggerInfo.ID> = []

    func displayed(_ triggers: [TriggerInfo]) -> [TriggerInfo] {
        let query = SidebarNameQuery(searchText)
        let filtered = query.isEmpty ? triggers : triggers.filter { query.tier(of: $0.name) != nil }
        return TriggerListColumns.sorted(filtered, by: sortState)
    }

    func selectedTrigger(_ triggers: [TriggerInfo]) -> TriggerInfo? {
        let list = displayed(triggers)
        return list.first { selectedIDs.contains($0.id) } ?? list.first
    }

    func actionTarget(_ triggers: [TriggerInfo]) -> TriggerInfo? {
        let list = displayed(triggers)
        let selected = list.filter { selectedIDs.contains($0.id) }
        guard selected.count <= 1 else { return nil }
        return selected.first ?? list.first
    }

    func select(_ ids: Set<TriggerInfo.ID>) {
        guard ids != selectedIDs else { return }
        selectedIDs = ids
    }

    func ensureSelection(_ triggers: [TriggerInfo]) {
        let kept = selectedIDs.intersection(triggers.map(\.id))
        select(kept.isEmpty ? Set(triggers.first.map { [$0.id] } ?? []) : kept)
    }
}

enum TriggerListColumns {
    static let nameColumn = 0
    static let enabledColumn = 3

    static var defaultSort: SortState {
        SortState(
            columns: [SortColumn(columnIndex: nameColumn, direction: .ascending, columnName: String(localized: "Name"))],
            source: .user
        )
    }

    static func titles(showsEnabled: Bool) -> [String] {
        let base = [String(localized: "Name"), String(localized: "Timing"), String(localized: "Event")]
        return showsEnabled ? base + [String(localized: "Enabled")] : base
    }

    internal static func widths(showsEnabled: Bool) -> [CGFloat] {
        showsEnabled ? [220, 90, 150, 70] : [240, 90, 160]
    }

    internal static func minimumWidths(showsEnabled: Bool) -> [CGFloat] {
        showsEnabled ? [140, 70, 90, 60] : [140, 70, 90]
    }

    static func values(for trigger: TriggerInfo, showsEnabled: Bool) -> [String] {
        let base = [trigger.name, trigger.timing, trigger.event]
        guard showsEnabled else { return base }
        return base + [trigger.enabled.map { $0 ? "YES" : "NO" } ?? ""]
    }

    static func spokenValues(for trigger: TriggerInfo, showsEnabled: Bool) -> [Int: String] {
        guard showsEnabled, let enabled = trigger.enabled else { return [:] }
        return [enabledColumn: enabled ? String(localized: "Enabled") : String(localized: "Disabled")]
    }

    static func sorted(_ triggers: [TriggerInfo], by state: SortState) -> [TriggerInfo] {
        guard !state.columns.isEmpty else { return triggers }
        let keyed = triggers.enumerated().map { offset, trigger in
            (offset: offset, trigger: trigger, values: values(for: trigger, showsEnabled: true))
        }
        return keyed.sorted { lhs, rhs in
            for column in state.columns where lhs.values.indices.contains(column.columnIndex) {
                let comparison = lhs.values[column.columnIndex].localizedStandardCompare(rhs.values[column.columnIndex])
                guard comparison != .orderedSame else { continue }
                return column.direction == .ascending
                    ? comparison == .orderedAscending
                    : comparison == .orderedDescending
            }
            return lhs.offset < rhs.offset
        }
        .map(\.trigger)
    }
}

enum TriggerEditSource {
    // `statement` is only the action body on some engines, and an editor seeded with it saves the body in place of the trigger.
    static func resolve(
        _ trigger: TriggerInfo,
        table: String,
        schema: String?,
        databaseType: DatabaseType,
        on driver: any DatabaseDriver
    ) async throws -> String {
        if let editable = try? await driver.fetchTriggerDefinition(name: trigger.name, table: table, schema: schema), !editable.isEmpty {
            return editable
        }
        do {
            let source = try await driver.fetchTriggerDDL(trigger)
            if !source.isEmpty { return source }
        } catch {
            guard TriggerStatementShape.createsTrigger(trigger.statement, databaseType: databaseType) else { throw error }
        }
        guard TriggerStatementShape.createsTrigger(trigger.statement, databaseType: databaseType) else {
            throw PluginObjectSourceError.unsupported(trigger.name)
        }
        return trigger.statement
    }
}

private struct TriggerEditorSheetItem: Identifiable {
    let id = UUID()
    let mode: TriggerEditorView.Mode
    let sql: String
}

struct TriggerDetailView: View {
    let triggers: [TriggerInfo]
    let scope: DatabaseScope
    let connection: DatabaseConnection
    let tableName: String
    let isLoading: Bool
    var failure: String?
    var onRetry: () -> Void = {}
    let canEdit: Bool

    @StateObject private var state = TriggerInspectorState()
    // The split hosts each pane in a root of its own, which the environment does not reach.
    @Environment(\.shownCodeTabId) private var shownCodeTabId
    @State private var editorSheet: TriggerEditorSheetItem?
    @State private var pendingDelete: TriggerInfo?
    @State private var actionError: String?

    var body: some View {
        if let failure, triggers.isEmpty {
            UnavailableStateView {
                Label(String(localized: "Couldn't Read the Triggers"), systemImage: "exclamationmark.triangle")
            } description: {
                Text(failure)
            } actions: {
                Button(String(localized: "Try Again"), action: onRetry)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .gridStandInBackground()
        } else if isLoading {
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .gridStandInBackground()
        } else if triggers.isEmpty {
            emptyState
        } else {
            populated
        }
    }

    private var emptyState: some View {
        VStack(spacing: 0) {
            if canEdit {
                TriggerActionBar(triggers: triggers, state: state, canEdit: canEdit, onNew: newTrigger, onEdit: editTrigger, onDelete: { pendingDelete = $0 })
                Divider()
            }
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Triggers"),
                message: String(localized: "This table has no triggers. Triggers run automatically when rows are inserted, updated, or deleted."),
                systemImage: "bolt"
            )))
            .gridStandInBackground()
        }
        .sheet(item: $editorSheet, content: makeEditorSheet(for:))
    }

    private var populated: some View {
        VStack(spacing: 0) {
            if canEdit {
                TriggerActionBar(triggers: triggers, state: state, canEdit: canEdit, onNew: newTrigger, onEdit: editTrigger, onDelete: { pendingDelete = $0 })
                Divider()
            }
            AutosavingSplitView(
                autosaveName: "com.TablePro.triggerSplit",
                isVertical: false,
                primaryMinimum: 120,
                secondaryMinimum: 180
            ) {
                TriggerListPane(triggers: triggers, databaseType: connection.type, state: state)
            } secondary: {
                TriggerDetailPane(triggers: triggers, state: state, databaseType: connection.type)
                    .environment(\.shownCodeTabId, shownCodeTabId)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear { state.ensureSelection(triggers) }
        .onChange(of: triggers) { newTriggers in state.ensureSelection(newTriggers) }
        .sheet(item: $editorSheet, content: makeEditorSheet(for:))
        .confirmationDialog(
            String(format: String(localized: "Drop trigger “%@”?"), pendingDelete?.name ?? ""),
            isPresented: Binding(get: { pendingDelete != nil }, set: { if !$0 { pendingDelete = nil } }),
            titleVisibility: .visible
        ) {
            Button(String(localized: "Drop Trigger"), role: .destructive) {
                if let trigger = pendingDelete { performDelete(trigger) }
                pendingDelete = nil
            }
            Button(String(localized: "Cancel"), role: .cancel) { pendingDelete = nil }
        }
        .alert(
            String(localized: "Trigger operation failed"),
            isPresented: Binding(get: { actionError != nil }, set: { if !$0 { actionError = nil } })
        ) {
            Button(String(localized: "OK"), role: .cancel) { actionError = nil }
        } message: {
            Text(verbatim: RevealedText(actionError ?? "").plainText)
        }
    }

    private func makeEditorSheet(for item: TriggerEditorSheetItem) -> some View {
        TriggerEditorView(
            scope: scope,
            connection: connection,
            tableName: tableName,
            mode: item.mode,
            initialSQL: item.sql,
            onClose: { editorSheet = nil }
        )
    }

    private func newTrigger() {
        let scope = scope
        let tableName = tableName
        Task {
            let generated = try? await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
                driver.createTriggerTemplate(table: tableName, schema: scope.schema)
            }
            let template = (generated ?? nil)
                ?? "CREATE TRIGGER trigger_name\nAFTER INSERT ON \(tableName)\nBEGIN\nEND;"
            editorSheet = TriggerEditorSheetItem(mode: .create, sql: template)
        }
    }

    private func editTrigger(_ trigger: TriggerInfo) {
        Task {
            let scope = scope
            let tableName = tableName
            let databaseType = connection.type
            do {
                let source = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
                    try await TriggerEditSource.resolve(
                        trigger, table: tableName, schema: scope.schema, databaseType: databaseType, on: driver
                    )
                }
                editorSheet = TriggerEditorSheetItem(
                    mode: .edit(originalName: trigger.name, originalDefinition: source),
                    sql: source
                )
            } catch {
                actionError = String(
                    format: String(localized: "The definition of trigger “%@” could not be read, so it cannot be edited: %@"),
                    trigger.name,
                    error.localizedDescription
                )
            }
        }
    }

    private func performDelete(_ trigger: TriggerInfo) {
        Task {
            do {
                try await TriggerEditing.drop(
                    scope: scope,
                    connection: connection,
                    tableName: tableName,
                    name: trigger.name
                )
            } catch {
                actionError = GatedOperationFailure(error).message
            }
        }
    }
}

private struct TriggerActionBar: View {
    let triggers: [TriggerInfo]
    @ObservedObject var state: TriggerInspectorState
    let canEdit: Bool
    let onNew: () -> Void
    let onEdit: (TriggerInfo) -> Void
    let onDelete: (TriggerInfo) -> Void

    var body: some View {
        let target = state.actionTarget(triggers)
        HStack(spacing: 8) {
            Button(action: onNew) {
                Label("New Trigger", systemImage: "plus")
            }
            Button {
                if let target { onEdit(target) }
            } label: {
                Label("Edit", systemImage: "pencil")
            }
            .disabled(target == nil)
            Button {
                if let target { onDelete(target) }
            } label: {
                Label("Delete", systemImage: "trash")
            }
            .disabled(target == nil)
            Spacer()
        }
        .buttonStyle(.borderless)
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
    }
}

internal struct TriggerListPane: View {
    internal let triggers: [TriggerInfo]
    internal let databaseType: DatabaseType
    @ObservedObject internal var state: TriggerInspectorState

    @StateObject private var grid = StructureListGridModel<TriggerInfo.ID>(
        accessibilityLabel: StructurePane.triggers.displayName
    )

    private var showsEnabled: Bool { triggers.contains { $0.enabled != nil } }

    internal var body: some View {
        VStack(spacing: 0) {
            NativeSearchField(text: $state.searchText, placeholder: String(localized: "Filter"))
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
            Divider()
            table
        }
    }

    private var table: some View {
        let showsEnabled = showsEnabled
        let inspector = state
        let rows = inspector.displayed(triggers).map { trigger in
            StructureListRow(
                id: trigger.id,
                values: TriggerListColumns.values(for: trigger, showsEnabled: showsEnabled),
                spokenValues: TriggerListColumns.spokenValues(for: trigger, showsEnabled: showsEnabled)
            )
        }
        return StructureListGrid(
            model: grid,
            columns: TriggerListColumns.titles(showsEnabled: showsEnabled),
            defaultWidths: TriggerListColumns.widths(showsEnabled: showsEnabled),
            minimumWidths: TriggerListColumns.minimumWidths(showsEnabled: showsEnabled),
            rows: rows,
            databaseType: databaseType,
            selectedIDs: inspector.selectedIDs,
            select: { inspector.select($0) },
            sortState: $state.sortState
        )
    }
}

private struct TriggerDetailPane: View {
    let triggers: [TriggerInfo]
    @ObservedObject var state: TriggerInspectorState
    let databaseType: DatabaseType

    var body: some View {
        if let trigger = state.selectedTrigger(triggers) {
            let source = trigger.definition ?? trigger.statement
            VStack(spacing: 0) {
                if !trigger.attributes.isEmpty {
                    ObjectAttributeStrip(attributes: trigger.attributes)
                    Divider()
                }
                CodeViewer(source, databaseType: databaseType, layout: .source, accessibilityIdentifier: "trigger-definition")
            }
            .showsCode(ShownCode(
                text: source,
                fileName: exportFileName(for: trigger),
                queryTabTitle: trigger.name,
                queryText: trigger.statement.isEmpty ? nil : trigger.statement
            ))
        } else {
            UnavailableStateView.search(text: state.searchText)
        }
    }

    private func exportFileName(for trigger: TriggerInfo) -> String {
        DatabaseObjectRef(trigger: trigger, database: "").suggestedFileName
    }
}

// What the driver said about the trigger, in the order it said it, which the list's columns do not show.
private struct ObjectAttributeStrip: View {
    let attributes: [ObjectAttribute]

    private let columns = [GridItem(.adaptive(minimum: 180, maximum: 320), alignment: .leading)]

    var body: some View {
        LazyVGrid(columns: columns, alignment: .leading, spacing: 6) {
            ForEach(attributes) { attribute in
                LabeledContent(attribute.label) {
                    Text(attribute.value)
                        .textSelection(.enabled)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(attribute.value)
                }
                .font(.caption)
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.horizontal)
        .padding(.vertical, 8)
        .paneBarBackground()
    }
}
