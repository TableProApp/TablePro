//
//  StoredRowOverlay.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// The display delta over an immutable `StoredResult` (ADR 0063): the cells the user edited on a stored row, the rows
// inserted (which the store never holds), and the stored rows deleted but kept on screen until saved. `TableRows`
// composites it over the store at read, in place of baking edits into a row buffer. A value type keyed by row identity,
// so a Sendable `TableRows` carries it to off-main readers as the mutated array once did, and a result with no edit
// keeps no entry. Absent fields, unloaded cells and export snapshots stay in `SparseRowState`; nothing here reaches the
// store.
struct StoredRowOverlay: Equatable, Sendable {
    // A row the user inserted, shown after the stored rows in the order added. It carries its own values because the
    // store holds only what was fetched.
    struct InsertedRow: Equatable, Sendable {
        let id: RowID
        var values: ContiguousArray<PluginCellValue>
    }

    private(set) var edits: [RowID: [Int: PluginCellValue]] = [:]
    private(set) var inserted: [InsertedRow] = []
    private(set) var deleted: Set<RowID> = []
    // Offset into `inserted` per id, so a lookup by id is O(1): a read composites the overlay for every drawn and copied
    // row, and a linear scan made that O(inserted) per cell.
    private var insertedIndexByID: [RowID: Int] = [:]

    var isEmpty: Bool { edits.isEmpty && inserted.isEmpty && deleted.isEmpty }
    var insertedCount: Int { inserted.count }

    // MARK: Reads

    // The staged value for a stored cell, or nil to read the store's value. Absent is the caller's (SparseRowState).
    func editedValue(_ id: RowID, column: Int) -> PluginCellValue? {
        edits[id]?[column]
    }

    func isDeleted(_ id: RowID) -> Bool {
        deleted.contains(id)
    }

    func insertedRow(withID id: RowID) -> InsertedRow? {
        guard let index = insertedIndexByID[id], inserted.indices.contains(index) else { return nil }
        return inserted[index]
    }

    func insertedRow(at offset: Int) -> InsertedRow? {
        inserted.indices.contains(offset) ? inserted[offset] : nil
    }

    // MARK: Stored-row edits

    mutating func setEdit(_ id: RowID, column: Int, value: PluginCellValue) {
        edits[id, default: [:]][column] = value
    }

    // Drops one cell's edit, so the cell reads the store again; the row leaves the map once it has no edit left.
    mutating func clearEdit(_ id: RowID, column: Int) {
        guard var row = edits[id] else { return }
        row.removeValue(forKey: column)
        if row.isEmpty {
            edits.removeValue(forKey: id)
        } else {
            edits[id] = row
        }
    }

    // Masks the overlay's own values for the given columns, as the row buffer masks its cells when a rule is added, so
    // a read of an edited or inserted cell in a newly masked column matches the buffer.
    mutating func maskValues<C: Sequence>(columns: C, _ mask: (PluginCellValue, Int) -> PluginCellValue)
        where C.Element == Int {
        let columns = Set(columns)
        guard !columns.isEmpty else { return }
        for id in Array(edits.keys) {
            guard var cells = edits[id] else { continue }
            for (column, value) in cells where columns.contains(column) {
                cells[column] = mask(value, column)
            }
            edits[id] = cells
        }
        for index in inserted.indices {
            for column in columns where column < inserted[index].values.count {
                inserted[index].values[column] = mask(inserted[index].values[column], column)
            }
        }
    }

    // MARK: Inserted rows

    mutating func appendInserted(id: RowID, values: ContiguousArray<PluginCellValue>) {
        guard insertedIndexByID[id] == nil else { return }
        insertedIndexByID[id] = inserted.count
        inserted.append(InsertedRow(id: id, values: values))
    }

    // Puts a removed inserted row back where it was, for an undo. Clamped to the ends.
    mutating func insertInserted(id: RowID, values: ContiguousArray<PluginCellValue>, at offset: Int) {
        guard insertedIndexByID[id] == nil else { return }
        inserted.insert(InsertedRow(id: id, values: values), at: min(max(offset, 0), inserted.count))
        reindexInserted()
    }

    mutating func editInserted(_ id: RowID, column: Int, value: PluginCellValue) {
        guard let index = insertedIndexByID[id], inserted.indices.contains(index) else { return }
        guard column >= 0, column < inserted[index].values.count else { return }
        inserted[index].values[column] = value
    }

    @discardableResult
    mutating func removeInserted(_ id: RowID) -> Int? {
        guard let index = insertedIndexByID[id] else { return nil }
        inserted.remove(at: index)
        reindexInserted()
        return index
    }

    // Offsets past an insert or remove shifted, so the id index is rebuilt. Both are undo-rare, unlike a plain append.
    private mutating func reindexInserted() {
        insertedIndexByID.removeAll(keepingCapacity: true)
        for (offset, row) in inserted.enumerated() {
            insertedIndexByID[row.id] = offset
        }
    }

    // MARK: Deletes

    mutating func markDeleted<S: Sequence>(_ ids: S) where S.Element == RowID {
        deleted.formUnion(ids)
    }

    mutating func restore(_ id: RowID) {
        deleted.remove(id)
    }

    // Drops every trace of a row, for a result that no longer holds it.
    mutating func removeRow(_ id: RowID) {
        edits.removeValue(forKey: id)
        deleted.remove(id)
        removeInserted(id)
    }
}
