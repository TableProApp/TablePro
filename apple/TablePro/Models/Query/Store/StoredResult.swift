//
//  StoredResult.swift
//  TablePro
//

import Foundation
import TableProFFI
import TableProPluginKit

// The rows of one macOS result, held in the core's columnar store (ADR 0063) in place of a Swift row buffer. Built off
// the main actor from the plugin's frozen `[[PluginCellValue]]`, read one cell at a time for cold paths and a window at
// a time for the grid. A result paginates in: `building` opens the store, `append` adds each page the readers see at
// once, `finish` seals it. Every read call is safe to share across threads; a windowed read opens its own
// `StoredResultReader`, which is not. One pipeline fills the store, so `append`/`finish` are not called concurrently.
final class StoredResult: @unchecked Sendable {
    let set: TableProFFI.ResultSet
    let columnCount: Int
    // Held while the result can still grow; nil once `finish` seals it or the result wraps an already-built set (a
    // finished store, or `ResultSet.sorted`).
    private var builder: HostResultBuilder?

    init(set: TableProFFI.ResultSet) {
        self.set = set
        self.columnCount = set.columns().count
        self.builder = nil
    }

    private init(builder: HostResultBuilder) {
        self.builder = builder
        self.set = builder.set()
        self.columnCount = set.columns().count
    }

    // Opens a store the caller fills page by page with `append`, then seals with `finish`. `columnKinds` types each
    // column so the store sorts and filters it by value; nil (the default) keeps every column untyped text, as the
    // frozen `[[PluginCellValue]]` path does.
    static func building(columns: [String], columnTypeNames: [String], columnKinds: [ValueKind]? = nil) -> StoredResult {
        StoredResult(
            builder: HostResultBuilder(index: 0, columns: hostColumns(names: columns, typeNames: columnTypeNames, kinds: columnKinds))
        )
    }

    // Opens a column-batch sink that writes straight into this building store (#4523), or nil once it is sealed.
    // `rowCap` is the most rows the read may hold, or 0 for no cap. One task fills the sink.
    func openSink(rowCap: UInt64) -> ResultBatchSink? {
        guard let builder else { return nil }
        return ResultBatchSink(builder, rowCap: rowCap)
    }

    // The rows the store holds now; it may still be filling. Clamped to Int for a 64-bit host.
    var rowCount: Int { Int(clamping: set.rowCount()) }

    // self. so the parser does not read a leading `set` in the getter body as a setter accessor.
    var isFinished: Bool { self.set.isFinished() }

    var columns: [ResultColumnInfo] { self.set.columns() }

    // The bytes the core store keeps for this result's rows, for the app-wide off-screen budget (#4556); zero once spilled.
    var heldBytes: UInt64 { self.set.heldBytes() }

    // Whether the rows live in a file instead of the heap. A read brings them back with no query.
    var isSpilled: Bool { self.set.isSpilled() }

    // Writes the rows to a file under `cacheDir` and frees the heap. Returns whether it spilled; the rows read back
    // identical with no query. A still-filling, already-spilled, empty, or opaque-valued result stays resident.
    func spill(toCacheDir cacheDir: String) -> Bool { self.set.spill(cacheDir: cacheDir) }

    // The name of a column with a value the driver could not read, which every read here gives as empty.
    var unreadableColumn: String? {
        self.set.undecodableColumn().map { self.set.columns()[Int($0)].name }
    }

    // One cell's whole text, nil for SQL NULL. Thread-safe, for a cold reader that wants a single value, not a window.
    func cellText(row: Int, column: Int) -> String? {
        guard row >= 0, column >= 0, column < columnCount else { return nil }
        return (try? set.cellText(row: UInt64(row), column: UInt32(column))) ?? nil
    }

    // The original cell as a PluginCellValue, to rebuild a row off the store: bytes for a binary cell, text for any
    // other value, null for SQL NULL. Two cold reads; `cellBytes` answers non-nil only for a binary value, so it sorts
    // bytes from the hex text `cellText` would give them. The grid reads a window, not this.
    func cell(row: Int, column: Int) -> PluginCellValue {
        guard row >= 0, column >= 0, column < columnCount else { return .null }
        if let bytes = (try? set.cellBytes(row: UInt64(row), column: UInt32(column), maxBytes: UInt64.max)) ?? nil {
            return .bytes(Data(bytes.bytes))
        }
        if let text = (try? set.cellText(row: UInt64(row), column: UInt32(column))) ?? nil {
            return .text(text)
        }
        return .null
    }

    // The text a value filter on the cell's column reads back as the stored value, nil where none binds again.
    func filterText(row: Int, column: Int) -> String? {
        guard row >= 0, column >= 0, column < columnCount else { return nil }
        return (try? set.filterText(row: UInt64(row), column: UInt32(column))) ?? nil
    }

    // A reader for windowed grid reads. It belongs to one thread; a second reader on another thread opens its own.
    func makeReader() -> StoredResultReader? { StoredResultReader(set) }

    // Rows fed to the host builder in one append, so the boundary copy holds one batch at a time.
    static let fillBatchRows = 4_096

    // Appends rows to a store still building, in `fillBatchRows` batches. A no-op once `finish` sealed the store.
    func append<Rows: Sequence>(_ rows: Rows) where Rows.Element: Sequence, Rows.Element.Element == PluginCellValue {
        guard let builder else { return }
        var batch: [[HostCell]] = []
        batch.reserveCapacity(Self.fillBatchRows)
        for row in rows {
            batch.append(row.map(HostCell.init(_:)))
            if batch.count >= Self.fillBatchRows {
                _ = builder.append(rows: batch)
                batch.removeAll(keepingCapacity: true)
            }
        }
        if !batch.isEmpty {
            _ = builder.append(rows: batch)
        }
    }

    // Seals the store: `totalRows` is the full count when known, `cut` the driver's truncation flag. Drops the builder,
    // so a later `append` cannot break the finished count.
    func finish(totalRows: UInt64? = nil, cut: Bool) {
        builder?.finish(totalRows: totalRows, cut: cut)
        builder = nil
    }

    // Seals a committed result's store so the off-screen budget may spill it (#4556). The build path leaves the store
    // open; a result is committed only once it holds every row (Fetch All and pagination install a new store, they never
    // grow this one), so sealing at commit cannot drop a later page. Idempotent and a no-op once sealed. `cut` and the
    // total feed no macOS surface, so the store's own row count stands in for the total.
    func markComplete() {
        guard builder != nil else { return }
        finish(totalRows: UInt64(rowCount), cut: false)
    }

    // Fills a store off the caller from the plugin's rows in one pass. `columns`/`columnTypeNames` describe the result;
    // `cut` is the driver's truncation flag. Column types stay untyped text until the plugin adopts the column sink
    // (#4523), so the store returns each driver value verbatim and the app formats it as it does today.
    static func make<Rows: Sequence>(
        columns: [String],
        columnTypeNames: [String],
        rows: Rows,
        totalRows: UInt64? = nil,
        cut: Bool
    ) -> StoredResult where Rows.Element: Sequence, Rows.Element.Element == PluginCellValue {
        let stored = building(columns: columns, columnTypeNames: columnTypeNames)
        stored.append(rows)
        stored.finish(totalRows: totalRows, cut: cut)
        return stored
    }

    // ValueKind.other keeps every column untyped (ColumnType::untyped_text in the core), so the store returns the
    // driver value verbatim and sort/filter stay app-side. The cells here are the plugin's already-rendered text, so
    // a typed column would claim a kind its cells do not carry. The typed boundary is the plugin sink of #4523/#4531.
    private static func hostColumns(names: [String], typeNames: [String], kinds: [ValueKind]? = nil) -> [HostColumn] {
        names.enumerated().map { index, name in
            HostColumn(
                name: name,
                typeName: index < typeNames.count ? typeNames[index] : "",
                valueKind: kinds.map { index < $0.count ? $0[index] : .other } ?? .other
            )
        }
    }
}

private extension HostCell {
    init(_ cell: PluginCellValue) {
        switch cell {
        case .null: self = .null
        case .text(let text): self = .text(text: text)
        case .bytes(let bytes): self = .bytes(bytes: bytes)
        }
    }
}

// A windowed reader over one `StoredResult`, the macOS side of the window ABI (ADR 0003, 0063). It keeps a cursor that
// packs cells between fetches, so it belongs to one thread; the grid keeps one for its draw and a cold reader opens its
// own. Not Sendable.
final class StoredResultReader {
    private let cursor: ResultCursor

    init?(_ set: TableProFFI.ResultSet) {
        guard let cursor = ResultCursor(set) else { return nil }
        self.cursor = cursor
    }

    // The rows from `firstRow` and the columns from `firstColumn` the store holds, up to the counts asked for, each
    // cell cut at `maxCharacters`. nil when the window's text could pass 4 GiB. Valid until the next window.
    func window(
        firstRow: Int,
        rowCount: Int,
        firstColumn: Int,
        columnCount: Int,
        maxCharacters: Int,
        keepLineBreaks: Bool = false
    ) -> ResultWindow? {
        guard firstRow >= 0, firstColumn >= 0, rowCount >= 0, columnCount >= 0 else { return nil }
        return cursor.fetch(
            firstRow: UInt64(firstRow),
            rowCount: UInt32(clamping: rowCount),
            firstColumn: UInt32(clamping: firstColumn),
            columnCount: UInt32(clamping: columnCount),
            maxCharacters: UInt32(clamping: maxCharacters),
            keepLineBreaks: keepLineBreaks
        )
    }
}
