//
//  ChangeReview.swift
//  TablePro
//
//  A plan as Review Changes shows it: each row the save writes, beside the statements that write it.
//
//  Built from the plan's own steps, in their order, so the rows and the SQL are the ones Save runs. A row holds
//  positions in the review's statements, never SQL of its own.
//

import Foundation
import TableProPluginKit

struct ChangeReview: Sendable {
    enum ItemID: Hashable, Sendable {
        case everything
        case item(Int)
    }

    struct Item: Identifiable, Sendable {
        let position: Int
        // Nil for a statement that writes no row, such as a TRUNCATE.
        let row: ChangeReviewRow?
        // Positions in the review's statements, in the order they run.
        var statementRanges: [Range<Int>]
        // The rows its statements write, which is more than one for a batched DELETE.
        var rowsWrittenTogether: Int

        var id: ItemID { .item(position) }
    }

    struct Section: Identifiable, Sendable {
        // Nil for the statements that write no row.
        let table: RowWriteTable?
        let positions: Range<Int>
        let summary: PendingChangeSummary

        var id: Int { positions.lowerBound }
    }

    // What the sheet lists and copies, in the order it runs.
    let statements: [String]
    let items: [Item]
    let sections: [Section]

    var holdsRows: Bool { sections.contains { $0.table != nil } }

    func item(_ id: ItemID) -> Item? {
        guard case .item(let position) = id, items.indices.contains(position) else { return nil }
        return items[position]
    }

    func items(in section: Section) -> ArraySlice<Item> {
        items[section.positions]
    }

    func statements(of item: Item) -> [String] {
        item.statementRanges.flatMap { statements[$0] }
    }
}

extension DataWritePlan {
    // `followedBy` is what Save runs once the plan has landed: the sidebar's staged object changes.
    func changeReview(
        followedBy objectStatements: [String] = [],
        cells: ChangeReviewCells = ChangeReviewCells()
    ) -> ChangeReview {
        var statements = prologue
        var items: [ChangeReview.Item] = prologue.indices.map { Self.statementItem(at: $0, position: $0) }
        var positionsByChange: [UUID: Int] = [:]

        func add(_ rows: [RowWriteSource], writtenBy range: Range<Int>) {
            for source in rows {
                if let position = positionsByChange[source.change.id] {
                    if items[position].statementRanges.last != range {
                        items[position].statementRanges.append(range)
                    }
                    items[position].rowsWrittenTogether = max(items[position].rowsWrittenTogether, rows.count)
                    continue
                }
                guard let rowTable else { return }
                positionsByChange[source.change.id] = items.count
                items.append(ChangeReview.Item(
                    position: items.count,
                    row: ChangeReviewRow(source: source, table: rowTable, cells: cells),
                    statementRanges: [range],
                    rowsWrittenTogether: rows.count
                ))
            }
        }

        let displayed = stepDisplayStatements
        let shared = rowTable == nil ? nil : stepsSharingTheirRows
        for (index, step) in steps.enumerated() {
            let range = statements.count ..< statements.count + displayed[index].count
            statements += displayed[index]
            if let shared, shared.contains(index) {
                guard index == shared.lowerBound else { continue }
                let written = displayed[shared].reduce(0) { $0 + $1.count }
                add(step.rows, writtenBy: range.lowerBound ..< range.lowerBound + written)
            } else if step.rows.isEmpty || rowTable == nil {
                for statement in range {
                    items.append(Self.statementItem(at: statement, position: items.count))
                }
            } else {
                add(step.rows, writtenBy: range)
            }
        }

        for statement in epilogue + objectStatements {
            items.append(Self.statementItem(at: statements.count, position: items.count))
            statements.append(statement)
        }

        return ChangeReview(statements: statements, items: items, sections: Self.sections(of: items))
    }

    // A driver on PluginKit's default `generateRowWrites` names every row on its first statement and none on the rest,
    // so which one writes which row isn't known, and each row is shown with all of them.
    private var stepsSharingTheirRows: ClosedRange<Int>? {
        let writes = steps.indices.filter { steps[$0].kind == .rowWrite }
        guard let first = writes.first, let last = writes.last, first < last, !steps[first].rows.isEmpty,
              writes.dropFirst().allSatisfy({ steps[$0].rows.isEmpty })
        else { return nil }
        return first ... last
    }

    private static func statementItem(at statement: Int, position: Int) -> ChangeReview.Item {
        ChangeReview.Item(position: position, row: nil, statementRanges: [statement ..< statement + 1], rowsWrittenTogether: 0)
    }

    private static func sections(of items: [ChangeReview.Item]) -> [ChangeReview.Section] {
        var sections: [ChangeReview.Section] = []
        var start = 0
        while start < items.count {
            let table = items[start].row?.table
            let end = items[start...].firstIndex { ($0.row == nil) != (table == nil) } ?? items.count
            sections.append(ChangeReview.Section(
                table: table,
                positions: start ..< end,
                summary: summary(of: items[start ..< end])
            ))
            start = end
        }
        return sections
    }

    // By row, not by item: a row edited around another change is written in steps and is still one edited row.
    private static func summary(of items: ArraySlice<ChangeReview.Item>) -> PendingChangeSummary {
        var rows: [ChangeType: Set<RowID>] = [:]
        for item in items {
            guard let change = item.row?.source.change else { continue }
            rows[change.type, default: []].insert(change.rowID)
        }
        return PendingChangeSummary(
            added: rows[.insert]?.count ?? 0,
            edited: rows[.update]?.count ?? 0,
            deleted: rows[.delete]?.count ?? 0
        )
    }
}

// What the page knows about its cells and a change does not record. It names a value on screen and never the SQL.
struct ChangeReviewCells: Sendable {
    struct Unloaded: Equatable, Sendable {
        let byteCount: Int
        let head: String?
    }

    var columnTypes: [ColumnType] = []
    var unloaded: [RowID: [Int: Unloaded]] = [:]

    init() {}

    init(_ rows: TableRows) {
        columnTypes = rows.columnTypes
        for id in rows.rowIDsWithUnloadedValues {
            let heads = rows.unloadedHeads(of: id)
            unloaded[id] = Dictionary(uniqueKeysWithValues: rows.unloadedColumns(of: id).map { column, byteCount in
                (column, Unloaded(byteCount: byteCount, head: heads[column]))
            })
        }
    }

    func isBlob(_ column: Int) -> Bool {
        columnTypes.indices.contains(column) && columnTypes[column].isBlobType
    }
}

struct ReviewedValue: Equatable, Sendable {
    let value: PluginCellValue
    var isAbsent = false
    var isExpression = false
    var unloaded: ChangeReviewCells.Unloaded?
    // The driver read a binary column as text, which the grid shows as hex.
    var isBlob = false

    // Whether it can tell a row from another: NULL, a default the server fills in and empty text can't.
    var identifies: Bool {
        guard !isAbsent, unloaded == nil, !value.isColumnDefault(isExpression: isExpression) else { return false }
        switch value {
        case .null: return false
        case .text(let text): return !text.isEmpty
        case .bytes(let data): return !data.isEmpty
        }
    }
}

struct ReviewedCell: Identifiable, Equatable, Sendable {
    let id: Int
    let column: String
    let value: ReviewedValue
}

struct ReviewedCellChange: Identifiable, Equatable, Sendable {
    let id: Int
    let column: String
    let old: ReviewedValue
    let new: ReviewedValue
}

// Read when a row is shown, so a review of thousands of rows builds only the ones on screen.
struct ChangeReviewRow: Sendable {
    // How many values name a row whose table has no key.
    static let namedValueCount = 3

    let source: RowWriteSource
    let table: RowWriteTable
    let cells: ChangeReviewCells

    var kind: RowWriteKind {
        switch source.change.type {
        case .insert: return .insert
        case .update: return .update
        case .delete: return .delete
        }
    }

    // The cells an update sets, each with the value this step finds and the one it writes.
    var changedCells: [ReviewedCellChange] {
        guard kind == .update else { return [] }
        return source.change.cellChanges.map { change in
            ReviewedCellChange(
                id: change.columnIndex,
                column: change.columnName,
                old: storedValue(of: change),
                new: stagedValue(of: change)
            )
        }
    }

    // The whole row for a new or deleted one. For an update, what names it: its key, or every column without one.
    var storedCells: [ReviewedCell] {
        guard kind == .update else { return rowCells }
        let keys = keyCells
        return keys.isEmpty ? rowCells : keys
    }

    // The key the row has, or the first values that can tell it apart.
    var namingCells: [ReviewedCell] {
        let keys = keyCells
        guard keys.isEmpty || !keys.allSatisfy({ $0.value.identifies }) else { return keys }
        return Array(rowCells.lazy.filter { $0.value.identifies }.prefix(Self.namedValueCount))
    }

    // More of a new or deleted row, for the line under its name.
    var describingCells: [ReviewedCell] {
        guard kind != .update else { return [] }
        let named = Set(namingCells.map(\.id))
        return Array(
            rowCells.lazy.filter { $0.value.identifies && !named.contains($0.id) }.prefix(Self.namedValueCount)
        )
    }

    // Empty where the table has no key, or a column of it was never read.
    private var keyCells: [ReviewedCell] {
        guard !table.primaryKeyColumns.isEmpty else { return [] }
        let cells = rowCells
        let keys = table.primaryKeyColumns.compactMap { key in cells.first { $0.column == key } }
        return keys.count == table.primaryKeyColumns.count ? keys : []
    }

    private var rowCells: [ReviewedCell] {
        let change = source.change
        switch kind {
        case .insert:
            guard let values = source.insertedValues else {
                return change.cellChanges.map {
                    ReviewedCell(id: $0.columnIndex, column: $0.columnName, value: stagedValue(of: $0))
                }
            }
            return zip(table.columns, values).enumerated().map { index, cell in
                ReviewedCell(id: index, column: cell.0, value: ReviewedValue(
                    value: cell.1,
                    isAbsent: change.absentColumns.contains(index),
                    isExpression: change.expressionColumns.contains(index),
                    isBlob: cells.isBlob(index)
                ))
            }
        case .update, .delete:
            guard let values = change.originalRow else {
                return change.cellChanges.map {
                    ReviewedCell(id: $0.columnIndex, column: $0.columnName, value: storedValue(of: $0))
                }
            }
            return zip(table.columns, values).enumerated().map { index, cell in
                ReviewedCell(id: index, column: cell.0, value: ReviewedValue(
                    value: cell.1,
                    isAbsent: change.absentColumns.contains(index),
                    unloaded: unloaded(cell.1, column: index),
                    isBlob: cells.isBlob(index)
                ))
            }
        }
    }

    private func storedValue(of change: CellChange) -> ReviewedValue {
        ReviewedValue(
            value: change.oldValue,
            isAbsent: change.oldIsAbsent,
            isExpression: change.oldIsExpression,
            unloaded: unloaded(change.oldValue, column: change.columnIndex),
            isBlob: cells.isBlob(change.columnIndex)
        )
    }

    private func stagedValue(of change: CellChange) -> ReviewedValue {
        ReviewedValue(
            value: change.newValue,
            isAbsent: change.newIsAbsent,
            isExpression: change.newIsExpression,
            isBlob: cells.isBlob(change.columnIndex)
        )
    }

    // A value left on the server reads as NULL in the change, so the page says it is only not loaded.
    private func unloaded(_ value: PluginCellValue, column: Int) -> ChangeReviewCells.Unloaded? {
        value.isNull ? cells.unloaded[source.change.rowID]?[column] : nil
    }
}
