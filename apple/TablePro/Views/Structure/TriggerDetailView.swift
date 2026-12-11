//
//  TriggerDetailView.swift
//  TablePro
//

import AppKit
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

    // Only a trigger both shown and selected: a filter can hide the selection, and the first row shown was never
    // picked.
    func selectedTrigger(_ triggers: [TriggerInfo]) -> TriggerInfo? {
        displayed(triggers).first { selectedIDs.contains($0.id) }
    }

    func actionTarget(_ triggers: [TriggerInfo]) -> TriggerInfo? {
        let selected = displayed(triggers).filter { selectedIDs.contains($0.id) }
        return selected.count == 1 ? selected.first : nil
    }

    // A trigger's number is its place in the sorted list before the filter, so typing in Filter never renumbers.
    func rowNumbers(_ triggers: [TriggerInfo]) -> [TriggerInfo.ID: Int] {
        let sorted = TriggerListColumns.sorted(triggers, by: sortState)
        return Dictionary(sorted.enumerated().map { ($1.id, $0 + 1) }, uniquingKeysWith: { first, _ in first })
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

    // Enabled is the system checkbox, so its cell carries no text.
    static func values(for trigger: TriggerInfo, showsEnabled: Bool) -> [String] {
        let base = [trigger.name, trigger.timing, trigger.event]
        return showsEnabled ? base + [""] : base
    }

    static func checks(for trigger: TriggerInfo, showsEnabled: Bool) -> [Int: Bool] {
        guard showsEnabled, let enabled = trigger.enabled else { return [:] }
        return [enabledColumn: enabled]
    }

    static func spokenValues(for trigger: TriggerInfo, showsEnabled: Bool) -> [Int: String] {
        guard showsEnabled, let enabled = trigger.enabled else { return [:] }
        return [enabledColumn: enabled ? String(localized: "Enabled") : String(localized: "Disabled")]
    }

    private static func sortKeys(for trigger: TriggerInfo) -> [String] {
        [trigger.name, trigger.timing, trigger.event, trigger.enabled.map { $0 ? "1" : "0" } ?? ""]
    }

    static func sorted(_ triggers: [TriggerInfo], by state: SortState) -> [TriggerInfo] {
        guard !state.columns.isEmpty else { return triggers }
        let keyed = triggers.enumerated().map { offset, trigger in
            (offset: offset, trigger: trigger, values: sortKeys(for: trigger))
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

// The list the Triggers view shows: what the server listed with the staged changes laid over it.
struct TriggerStagedList: Equatable {
    let triggers: [TriggerInfo]
    let changes: [TriggerInfo.ID: StructureListChange]
    let entries: [TriggerInfo.ID: StagedTriggerChange]

    // A drop and a create of the same name read as one replaced trigger; Save still runs both, in order.
    static func merge(
        loaded: [TriggerInfo],
        staged: [StagedTriggerChange],
        table: String,
        schema: String?,
        databaseType: DatabaseType
    ) -> TriggerStagedList {
        var triggers: [TriggerInfo] = []
        var changes: [TriggerInfo.ID: StructureListChange] = [:]
        var entries: [TriggerInfo.ID: StagedTriggerChange] = [:]
        var creates = staged.filter { $0.kind == .create }
        for trigger in loaded {
            let entry = StagedTriggerChanges.entry(forExisting: trigger.name, in: staged)
            if entry?.isDrop == true, let index = creates.firstIndex(where: { $0.name == trigger.name }) {
                let replacement = creates.remove(at: index)
                triggers.append(trigger.showing(replacement.sql))
                changes[trigger.id] = .edited
                entries[trigger.id] = replacement
                continue
            }
            switch entry?.kind {
            case .edit:
                triggers.append(trigger.showing(entry?.sql ?? ""))
                changes[trigger.id] = .edited
            case .drop:
                triggers.append(trigger)
                changes[trigger.id] = .removed
            case .create, nil:
                triggers.append(trigger)
            }
            if let entry { entries[trigger.id] = entry }
        }
        for create in creates {
            var added = TriggerInfo(
                name: create.name,
                timing: TriggerStatementShape.timing(in: create.sql),
                event: TriggerStatementShape.events(in: create.sql),
                statement: create.sql,
                table: table,
                schema: schema,
                definition: create.sql
            )
            // Two staged creates of one name still list twice; the table part of the id is never shown.
            var copy = 1
            while triggers.contains(where: { $0.id == added.id }) {
                copy += 1
                added = TriggerInfo(
                    name: create.name, timing: added.timing, event: added.event, statement: create.sql,
                    table: "\(table)#\(copy)", schema: schema, definition: create.sql
                )
            }
            triggers.append(added)
            changes[added.id] = .added
            entries[added.id] = create
        }
        return TriggerStagedList(triggers: triggers, changes: changes, entries: entries)
    }
}

private extension TriggerInfo {
    func showing(_ sql: String) -> TriggerInfo {
        TriggerInfo(
            name: name, timing: timing, event: event, statement: sql, enabled: enabled, table: table, schema: schema,
            orientation: orientation, definition: sql, attributes: attributes
        )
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
    // The staged change this sheet edits, or the trigger it edits for the first time.
    let entryID: UUID?
    let existing: (name: String, definition: String)?
}

// The Triggers view: the list with + and - beneath it, the selected trigger's text below, and every create, edit
// and drop staged with the table's other changes until Save.
struct TriggerDetailView: View {
    let triggers: [TriggerInfo]
    @ObservedObject var changeManager: StructureChangeManager
    let scope: DatabaseScope
    let connection: DatabaseConnection
    let tableName: String
    let isLoading: Bool
    var failure: String?
    var onRetry: @MainActor () -> Void = {}
    let canEdit: Bool

    @StateObject private var state = TriggerInspectorState()
    // The split hosts each pane in a root of its own, which the environment does not reach.
    @Environment(\.shownCodeTabId) private var shownCodeTabId
    @State private var editorSheet: TriggerEditorSheetItem?

    private var staged: TriggerStagedList {
        TriggerStagedList.merge(
            loaded: triggers,
            staged: changeManager.stagedTriggers,
            table: tableName,
            schema: scope.schema,
            databaseType: connection.type
        )
    }

    var body: some View {
        if let failure, triggers.isEmpty {
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Triggers"),
                message: failure,
                primary: PaneAction(String(localized: "Try Again"), identifier: "structure-triggers-retry", perform: onRetry)
            )))
            .gridStandInBackground()
        } else if isLoading {
            StatePane(.loading(PaneState.Loading(title: String(localized: "Loading triggers"))))
                .gridStandInBackground()
        } else {
            content(staged)
        }
    }

    private func content(_ list: TriggerStagedList) -> some View {
        VStack(spacing: 0) {
            if list.triggers.isEmpty {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "No Triggers"),
                    message: String(localized: "Triggers run automatically when rows are inserted, updated, or deleted."),
                    systemImage: "bolt",
                    primary: canEdit
                        ? PaneAction(String(localized: "New Trigger…"), identifier: "structure-triggers-add-first") { newTrigger() }
                        : nil
                )))
                .gridStandInBackground()
            } else {
                AutosavingSplitView(
                    autosaveName: "com.TablePro.triggerSplit",
                    isVertical: false,
                    primaryMinimum: 160,
                    secondaryMinimum: 180,
                    primaryThicknessFraction: 0.4
                ) {
                    // Under the list it adds to and removes from, as Columns has its + and - under its grid.
                    VStack(spacing: 0) {
                        TriggerListPane(
                            triggers: list.triggers,
                            databaseType: connection.type,
                            state: state,
                            changes: list.changes,
                            onOpen: canEdit ? { _ in editSelected() } : nil
                        )
                        if canEdit { listBar(list) }
                    }
                } secondary: {
                    TriggerDetailPane(triggers: list.triggers, state: state, databaseType: connection.type)
                        .environment(\.shownCodeTabId, shownCodeTabId)
                }
            }
            if canEdit, list.triggers.isEmpty {
                listBar(list)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear { state.ensureSelection(list.triggers) }
        .onChange(of: list.triggers) { newTriggers in state.ensureSelection(newTriggers) }
        .sheet(item: $editorSheet, content: makeEditorSheet(for:))
    }

    private func listBar(_ list: TriggerStagedList) -> some View {
        ListBar {
            AddRemoveControlGroup(
                addLabel: String(localized: "New Trigger"),
                removeLabel: String(localized: "Drop Trigger"),
                canAdd: !changeManager.isHeldForSave,
                canRemove: canDrop(list),
                addIdentifier: "structure-triggers-add",
                removeIdentifier: "structure-triggers-remove",
                onAdd: newTrigger,
                onRemove: dropSelected
            )
        }
    }

    private func canDrop(_ list: TriggerStagedList) -> Bool {
        guard !changeManager.isHeldForSave, let target = state.actionTarget(list.triggers) else { return false }
        return list.changes[target.id] != .removed
    }

    private func makeEditorSheet(for item: TriggerEditorSheetItem) -> some View {
        TriggerEditorView(
            tableName: tableName,
            databaseType: connection.type,
            mode: item.mode,
            initialSQL: item.sql,
            onDone: { sql in
                editorSheet = nil
                stage(sql, from: item)
            },
            onCancel: { editorSheet = nil }
        )
    }

    private func stage(_ sql: String, from item: TriggerEditorSheetItem) {
        let current = changeManager.stagedTriggers
        let updated: [StagedTriggerChange]
        switch item.mode {
        case .create where item.entryID == nil:
            updated = StagedTriggerChanges.creating(sql, databaseType: connection.type, in: current)
        case .create, .edit:
            updated = StagedTriggerChanges.editing(
                item.entryID,
                existing: item.existing?.name,
                originalDefinition: item.existing?.definition ?? "",
                sql: sql,
                databaseType: connection.type,
                in: current
            )
        }
        let actionName = item.mode == .create && item.entryID == nil
            ? String(localized: "New Trigger")
            : String(localized: "Edit Trigger")
        changeManager.stageTriggers(updated, actionName: actionName)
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
            editorSheet = TriggerEditorSheetItem(mode: .create, sql: template, entryID: nil, existing: nil)
        }
    }

    // Read when pressed, not captured: the grid keeps the closure it was loaded with while the staged text moves on.
    private func editSelected() {
        let list = staged
        guard let target = state.actionTarget(list.triggers), list.changes[target.id] != .removed else { return }
        if let entry = list.entries[target.id] {
            let mode: TriggerEditorView.Mode = entry.kind == .create && list.changes[target.id] == .added
                ? .create
                : .edit(name: target.name)
            editorSheet = TriggerEditorSheetItem(mode: mode, sql: entry.sql, entryID: entry.id, existing: nil)
            return
        }
        let scope = scope
        let tableName = tableName
        let databaseType = connection.type
        Task {
            do {
                let source = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
                    try await TriggerEditSource.resolve(
                        target, table: tableName, schema: scope.schema, databaseType: databaseType, on: driver
                    )
                }
                editorSheet = TriggerEditorSheetItem(
                    mode: .edit(name: target.name), sql: source, entryID: nil, existing: (target.name, source)
                )
            } catch {
                AlertHelper.showError(
                    error,
                    title: String(format: String(localized: "Couldn't Read \u{201C}%@\u{201D}"), target.name),
                    window: NSApp.keyWindow
                )
            }
        }
    }

    private func dropSelected() {
        let list = staged
        guard canDrop(list), let target = state.actionTarget(list.triggers) else { return }
        let entry = list.entries[target.id]
        let current = changeManager.stagedTriggers
        let updated: [StagedTriggerChange]
        if list.changes[target.id] == .added, let entry {
            updated = StagedTriggerChanges.unstaging(entry.id, in: current)
        } else if let entry, entry.kind == .create {
            // A replaced trigger: the create goes with the drop that preceded it.
            updated = StagedTriggerChanges.unstaging(entry.id, in: current)
        } else {
            updated = StagedTriggerChanges.dropping(target.name, entryID: entry?.id, in: current)
        }
        changeManager.stageTriggers(updated, actionName: String(localized: "Drop Trigger"))
    }
}

internal struct TriggerListPane: View {
    internal let triggers: [TriggerInfo]
    internal let databaseType: DatabaseType
    @ObservedObject internal var state: TriggerInspectorState
    internal var changes: [TriggerInfo.ID: StructureListChange] = [:]
    internal var onOpen: ((Set<TriggerInfo.ID>) -> Void)?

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
        let changes = changes
        let numbers = inspector.rowNumbers(triggers)
        let rows = inspector.displayed(triggers).map { trigger in
            StructureListRow(
                id: trigger.id,
                values: TriggerListColumns.values(for: trigger, showsEnabled: showsEnabled),
                spokenValues: TriggerListColumns.spokenValues(for: trigger, showsEnabled: showsEnabled),
                checks: TriggerListColumns.checks(for: trigger, showsEnabled: showsEnabled),
                change: changes[trigger.id],
                number: numbers[trigger.id]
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
            sortState: $state.sortState,
            checkboxColumns: showsEnabled ? [TriggerListColumns.enabledColumn] : [],
            open: onOpen,
            rowNumberCeiling: triggers.count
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
