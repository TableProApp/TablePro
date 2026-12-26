//
//  Row.swift
//  TablePro
//

import Foundation
import TableProPluginKit

enum RowID: Hashable, Sendable {
    case existing(Int)
    case inserted(UUID)

    var isInserted: Bool {
        if case .inserted = self { return true }
        return false
    }
}

// What a few rows carry beyond their values lives in `SparseRowState`, so a row of a million-row result stays small.
struct Row: Equatable, Sendable {
    var id: RowID
    var values: ContiguousArray<PluginCellValue>

    subscript(column: Int) -> PluginCellValue {
        get { column >= 0 && column < values.count ? values[column] : .null }
        set {
            guard column >= 0, column < values.count else { return }
            values[column] = newValue
        }
    }
}

// Keyed by row identity, as `rowLocators` is, so a sort, a value filter or a removal cannot hand one row's state to
// another. A row with none of it has no entry.
struct SparseRowState: Equatable, Sendable {
    // The columns a row has no field for, which only an engine that tells a missing field from NULL reports. Their
    // values read `.null`.
    private(set) var absentColumns: [RowID: Set<Int>] = [:]
    // Column to byte length of a value the page left on the server; it reads `.null` until loaded.
    private(set) var unloadedColumns: [RowID: [Int: Int]] = [:]
    // The first characters of an unloaded text, for the grid to show. Never a value: a reader of the row sees `.null`.
    private(set) var unloadedHeads: [RowID: [Int: String]] = [:]
    private(set) var exportSnapshots: [RowID: DocumentExportSnapshot] = [:]
    // Column to type for a new row's values copied from a row that had one; see `PluginQueryResult.valueTypes`.
    private(set) var copiedValueTypes: [RowID: [Int: String]] = [:]

    var isEmpty: Bool {
        absentColumns.isEmpty && unloadedColumns.isEmpty && unloadedHeads.isEmpty && exportSnapshots.isEmpty
            && copiedValueTypes.isEmpty
    }

    mutating func setAbsentColumns(_ columns: Set<Int>, for id: RowID) {
        Self.set(columns, for: id, in: &absentColumns)
    }

    mutating func setUnloadedColumns(_ columns: [Int: Int], for id: RowID) {
        Self.set(columns, for: id, in: &unloadedColumns)
        guard var heads = unloadedHeads[id] else { return }
        heads = heads.filter { columns[$0.key] != nil }
        Self.set(heads, for: id, in: &unloadedHeads)
    }

    mutating func setCopiedValueTypes(_ types: [Int: String], for id: RowID) {
        Self.set(types, for: id, in: &copiedValueTypes)
    }

    mutating func setUnloadedHeads(_ heads: [Int: String], for id: RowID) {
        Self.set(heads, for: id, in: &unloadedHeads)
    }

    // A column masked after its rows arrived shows only the sizes of its cut values.
    mutating func dropUnloadedHeads(inColumns columns: Set<Int>) {
        guard !unloadedHeads.isEmpty, !columns.isEmpty else { return }
        for (id, heads) in unloadedHeads {
            Self.set(heads.filter { !columns.contains($0.key) }, for: id, in: &unloadedHeads)
        }
    }

    mutating func setExportSnapshot(_ snapshot: DocumentExportSnapshot, for id: RowID) {
        exportSnapshots[id] = snapshot
    }

    mutating func setAbsent(_ isAbsent: Bool, column: Int, for id: RowID) {
        var columns = absentColumns[id] ?? []
        if isAbsent {
            columns.insert(column)
        } else {
            columns.remove(column)
        }
        setAbsentColumns(columns, for: id)
    }

    // Whether the column was still waiting on the server.
    mutating func removeUnloadedColumn(_ column: Int, for id: RowID) -> Bool {
        guard var columns = unloadedColumns[id], columns.removeValue(forKey: column) != nil else { return false }
        setUnloadedColumns(columns, for: id)
        return true
    }

    mutating func maskExportSnapshots(_ maskings: [TableRows.RowShape]) {
        guard !maskings.isEmpty else { return }
        exportSnapshots = exportSnapshots.mapValues { snapshot in
            var snapshot = snapshot
            snapshot.addMaskings(maskings)
            return snapshot
        }
    }

    mutating func dropExportSnapshots() {
        exportSnapshots = [:]
    }

    mutating func removeRow(_ id: RowID) {
        guard !isEmpty else { return }
        absentColumns.removeValue(forKey: id)
        unloadedColumns.removeValue(forKey: id)
        unloadedHeads.removeValue(forKey: id)
        exportSnapshots.removeValue(forKey: id)
        copiedValueTypes.removeValue(forKey: id)
    }

    // An empty dictionary answers a lookup without hashing, which is what keeps a result with no sparse state free.
    private static func set<Value: Collection>(_ value: Value, for id: RowID, in table: inout [RowID: Value]) {
        if !value.isEmpty {
            table[id] = value
        } else if !table.isEmpty {
            table.removeValue(forKey: id)
        }
    }
}

/// The driver's document for a row, with the masks an export writes it under. They go on when the document is exported,
/// so a page loaded or masked for the grid builds no document, and nothing reads one without them.
struct DocumentExportSnapshot: Equatable, Sendable {
    private let stored: PluginExportDocument
    let absentColumns: Set<Int>
    private var maskings: [TableRows.RowShape]

    init(document: PluginExportDocument, absentColumns: Set<Int>, maskings: [TableRows.RowShape]) {
        stored = document
        self.absentColumns = absentColumns
        self.maskings = maskings
    }

    var isMasked: Bool { !maskings.isEmpty }

    mutating func addMaskings(_ added: [TableRows.RowShape]) {
        maskings += added
    }

    // `fetchedValues` are the row's cells before any mask. A field an earlier rule masked keeps that mask.
    func document(fetchedValues: [PluginCellValue]) -> PluginExportDocument {
        guard isMasked else { return stored }
        var document = PluginExportDocument(fields: stored.fields, bsonSizeUpperBound: stored.bsonSizeUpperBound)
        var masked: Set<String> = []
        for shape in maskings {
            let newlyMasked = ExportDocumentMasking.maskedFields(in: document, shape: shape)
            document = ExportDocumentMasking.document(
                document, columns: shape.columns, masks: shape.masks, policy: shape.exportPolicy,
                table: shape.exportTable, excluding: masked, row: fetchedValues
            )
            masked.formUnion(newlyMasked)
        }
        return document
    }
}

/// A row's document taken for an export. Masking builds the fields, so it waits for the exporter to read the row.
struct RowExportDocument: Sendable {
    let snapshot: DocumentExportSnapshot
    let fetchedValues: [PluginCellValue]

    var document: PluginExportDocument { snapshot.document(fetchedValues: fetchedValues) }
}
