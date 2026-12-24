//
//  StructureListGrid.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProPluginKit

internal struct StructureListRow<ID: Hashable>: Hashable {
    internal let id: ID
    internal let values: [String]
    // Keyed by column, for a cell whose drawn text reads wrong aloud, such as YES for Enabled.
    internal var spokenValues: [Int: String] = [:]
    internal var tones: [Int: StructureListTone] = [:]
    // Keyed by column, for a yes-or-no value drawn as the system checkbox.
    internal var checks: [Int: Bool] = [:]
    // A change staged on the row, drawn as the Structure grids draw theirs.
    internal var change: StructureListChange?
    // The row's number when the owner lists only some rows: its place in the unfiltered list.
    internal var number: Int?
}

internal enum StructureListChange: Hashable {
    case added
    case edited
    case removed
}

// Status hues stay system under every theme, and the text still turns to the selection text on an
// emphasized selection, like the rest of the row.
internal enum StructureListTone: Hashable {
    case positive
    case caution
    case critical
    case secondary

    internal var color: NSColor {
        switch self {
        case .positive: return NoticeSeverity.success.nsTint
        case .caution: return NoticeSeverity.warning.nsTint
        case .critical: return NoticeSeverity.error.nsTint
        case .secondary: return .secondaryLabelColor
        }
    }
}

@MainActor
internal final class StructureListSelection<ID: Hashable>: ObservableObject {
    @Published internal var ids: Set<ID> = []
}

// The grid behind a read-only Structure or dashboard list. Each list row keeps one RowID for as long as
// its id is listed, so a refresh or a sort keeps the selection on the same record.
@MainActor
internal final class StructureListGridModel<ID: Hashable>: ObservableObject {
    internal let grid = HeldRowsGridAdapter(configuration: DataGridConfiguration())
    internal var onSelect: ((Set<ID>) -> Void)?
    internal var onOpen: ((Set<ID>) -> Void)? {
        didSet {
            grid.openRows = onOpen.map { open in
                { [weak self] rowIDs in
                    guard let self else { return false }
                    let ids = Set(rowIDs.compactMap { self.idByRowID[$0] })
                    guard !ids.isEmpty else { return false }
                    open(ids)
                    return true
                }
            }
        }
    }

    // The clicked row, then every targeted one.
    internal var rowMenu: ((ID, Set<ID>) -> [NSMenuItem])? {
        didSet {
            grid.rowMenuItems = rowMenu.map { menu in
                { [weak self] rowIDs, clicked in
                    guard let self, let clickedID = self.idByRowID[clicked] else { return [] }
                    return menu(clickedID, Set(rowIDs.compactMap { self.idByRowID[$0] }))
                }
            }
        }
    }

    internal private(set) var rowIDs: [ID] = []
    private var rowIDByID: [ID: RowID] = [:]
    private var idByRowID: [RowID: ID] = [:]
    private var nextRowNumber = 0
    private var loadedColumns: [String]?
    private var loadedRows: [StructureListRow<ID>]?
    private var syncedIDs: Set<ID> = []
    private let accessibilityLabel: String?

    internal init(accessibilityLabel: String? = nil) {
        self.accessibilityLabel = accessibilityLabel
        grid.onSelectionChange = { [weak self] rowIDs in
            self?.gridSelectionDidChange(rowIDs)
        }
    }

    internal var model: DataGridModel { grid.model }
    internal var tableRows: TableRows { grid.heldRows }

    internal func load(
        columns: [String],
        rows: [StructureListRow<ID>],
        defaultWidths: [CGFloat],
        minimumWidths: [CGFloat],
        databaseType: DatabaseType,
        sortState: SortState?,
        checkboxColumns: Set<Int> = [],
        rowNumberCeiling: Int? = nil,
        marksEmptyText: Bool = true
    ) {
        grid.rowNumberCeiling = rowNumberCeiling
        var configuration = Self.configuration(
            columns: columns,
            minimumWidths: minimumWidths,
            databaseType: databaseType,
            sorts: sortState != nil
        )
        configuration.checkboxColumns = checkboxColumns
        configuration.accessibilityLabel = accessibilityLabel
        configuration.marksEmptyText = marksEmptyText
        grid.model.configuration = configuration
        if let sortState {
            grid.model.store.sortState = sortState
        }
        guard loadedColumns != columns || loadedRows != rows else { return }
        if loadedColumns != columns {
            grid.model.store.columnLayout = StructureListGrid<ID>.layout(
                grid.model.store.columnLayout, columns: columns, defaultWidths: defaultWidths
            )
        }
        loadedColumns = columns
        loadedRows = rows
        grid.setRows(makeTableRows(for: rows, columns: columns))
    }

    private static func configuration(
        columns: [String],
        minimumWidths: [CGFloat],
        databaseType: DatabaseType,
        sorts: Bool
    ) -> DataGridConfiguration {
        var configuration = DataGridConfiguration()
        configuration.traits = DataGridEngineTraits(databaseType: databaseType)
        configuration.supportsValueFilter = false
        configuration.appliesRowCopyFormat = true
        configuration.supportsColumnSort = sorts
        configuration.columnMinimumWidths = StructureListGrid<ID>.minimumWidths(minimumWidths, columns: columns)
        configuration.commands = [.freezeColumns]
        return configuration
    }

    private func makeTableRows(for listed: [StructureListRow<ID>], columns: [String]) -> TableRows {
        var keptRowIDs: [ID: RowID] = [:]
        var rows = ContiguousArray<Row>()
        rows.reserveCapacity(listed.count)
        var tones: [RowID: [Int: NSColor]] = [:]
        var spoken: [RowID: [Int: String]] = [:]
        var checks: [RowID: [Int: Bool]] = [:]
        var changes: [RowID: RowVisualState] = [:]
        var numbers: [RowID: Int] = [:]
        for row in listed {
            let rowID: RowID
            if keptRowIDs[row.id] == nil {
                rowID = rowIDByID[row.id] ?? mintRowID()
                keptRowIDs[row.id] = rowID
            } else {
                rowID = mintRowID()
            }
            var values = ContiguousArray(row.values.prefix(columns.count).map(PluginCellValue.text))
            while values.count < columns.count {
                values.append(.text(""))
            }
            rows.append(Row(id: rowID, values: values))
            if let number = row.number {
                numbers[rowID] = number
            }
            if !row.tones.isEmpty {
                tones[rowID] = row.tones.mapValues(\.color)
            }
            if !row.spokenValues.isEmpty {
                spoken[rowID] = row.spokenValues
            }
            if !row.checks.isEmpty {
                checks[rowID] = row.checks
            }
            if let change = row.change {
                changes[rowID] = RowVisualState(
                    isDeleted: change == .removed,
                    isInserted: change == .added,
                    modifiedColumns: change == .edited ? Set(columns.indices) : []
                )
            }
        }
        rowIDByID = keptRowIDs
        idByRowID = Dictionary(keptRowIDs.map { ($0.value, $0.key) }, uniquingKeysWith: { first, _ in first })
        rowIDs = listed.map(\.id)
        grid.textTones = tones
        grid.spokenTexts = spoken
        grid.visualStates = changes
        grid.rowNumbers = numbers
        grid.checkboxState = checks.isEmpty ? nil : { rowID, column in checks[rowID]?[column.dataIndex] }
        return TableRows(
            rows: rows,
            columns: columns,
            columnTypes: Array(repeating: .text(rawType: nil), count: columns.count),
            columnNullable: Dictionary(columns.map { ($0, false) }, uniquingKeysWith: { first, _ in first })
        )
    }

    private func mintRowID() -> RowID {
        defer { nextRowNumber += 1 }
        return .existing(nextRowNumber)
    }

    internal func id(for rowID: RowID) -> ID? {
        idByRowID[rowID]
    }

    internal func rowID(for id: ID) -> RowID? {
        rowIDByID[id]
    }

    internal var selectedIDs: Set<ID> {
        Set(grid.model.selectedRowIDs.compactMap { idByRowID[$0] })
    }

    // The owner moved the selection itself.
    internal func syncSelection(_ ids: Set<ID>) {
        syncedIDs = ids
        guard selectedIDs != ids else { return }
        let rowIDs = ids.compactMap { rowIDByID[$0] }
        if rowIDs.isEmpty {
            grid.model.clearSelection()
        } else {
            grid.model.selectRows(rowIDs)
        }
    }

    // A filter or a reload that hides selected records shrinks the grid's selection; that is not the user's pick.
    private func gridSelectionDidChange(_ rowIDs: [RowID]) {
        let ids = Set(rowIDs.compactMap { idByRowID[$0] })
        guard ids != syncedIDs.filter({ rowIDByID[$0] != nil }) else { return }
        syncedIDs = ids
        onSelect?(ids)
    }
}

// A nil `sortState` turns header sorting off. `defaultWidths` and `minimumWidths` follow `columns` by index.
internal struct StructureListGrid<ID: Hashable>: View {
    @ObservedObject internal var model: StructureListGridModel<ID>
    internal let columns: [String]
    internal var defaultWidths: [CGFloat] = []
    internal var minimumWidths: [CGFloat] = []
    internal let rows: [StructureListRow<ID>]
    internal let databaseType: DatabaseType
    internal let selectedIDs: Set<ID>
    internal let select: (Set<ID>) -> Void
    internal var sortState: Binding<SortState>?
    internal var checkboxColumns: Set<Int> = []
    internal var open: ((Set<ID>) -> Void)?
    internal var menu: ((ID, Set<ID>) -> [NSMenuItem])?
    // The largest row number when the rows carry their own.
    internal var rowNumberCeiling: Int?
    // Off where a blank cell means "none", not an empty value.
    internal var marksEmptyText = true

    internal static func layout(
        _ layout: ColumnLayoutState,
        columns: [String],
        defaultWidths: [CGFloat]
    ) -> ColumnLayoutState {
        var filled = layout
        for (column, width) in zip(columns, defaultWidths) where filled.columnWidths[column] == nil {
            filled.columnWidths[column] = width
        }
        return filled
    }

    internal static func minimumWidths(_ widths: [CGFloat], columns: [String]) -> [String: CGFloat] {
        Dictionary(zip(columns, widths), uniquingKeysWith: { first, _ in first })
    }

    private struct LoadKey: Equatable {
        let columns: [String]
        let rows: [StructureListRow<ID>]
        let sortState: SortState?
    }

    // task(id:) runs with this body's values; onChange(of:) would run with the previous body's (measured).
    internal var body: some View {
        DataGridView(model: model.model)
            .task(id: LoadKey(columns: columns, rows: rows, sortState: sortState?.wrappedValue)) { load() }
            .onChange(of: selectedIDs) { model.syncSelection($0) }
    }

    private func load() {
        let sortState = sortState
        model.onSelect = select
        model.onOpen = open
        model.rowMenu = menu
        model.grid.onSortChange = sortState.map { binding in { binding.wrappedValue = $0 } }
        model.load(
            columns: columns,
            rows: rows,
            defaultWidths: defaultWidths,
            minimumWidths: minimumWidths,
            databaseType: databaseType,
            sortState: sortState?.wrappedValue,
            checkboxColumns: checkboxColumns,
            rowNumberCeiling: rowNumberCeiling,
            marksEmptyText: marksEmptyText
        )
        model.syncSelection(selectedIDs)
    }
}
