//
//  ClipboardService.swift
//  TablePro
//

import AppKit
import TableProPluginKit
import TableProTextEngine
import UniformTypeIdentifiers

struct GridRowsClipboardPayload: Codable, Equatable, Sendable {
    let columns: [String]
    let rows: [[PluginCellValue]]
    /// Row index to the columns that row has no field for, so a paste leaves them missing.
    var absentCells: [Int: Set<Int>]?
    /// Row index to the columns holding SQL the grid staged, so a paste stages it as SQL and every other value as text.
    var expressionCells: [Int: Set<Int>]?
    /// Row index to the types its values had of their own, by column, so a paste stores each value as it was.
    var valueTypes: [Int: [Int: String]]?
    /// The database's own type name of each column in `valueTypes`: only a column of that type can hold them.
    var valueTypeColumns: [Int: String]?
}

extension GridRowsClipboardPayload {
    /// Rows copied out of a grid, in the columns the copy carries. Every copy builds its payload
    /// here, so the fields a row has none of travel with its values rather than each copy path
    /// deciding for itself whether to carry them.
    ///
    /// `absentColumns` and `expressionColumns` are, per copied row, the data columns with no field and the data
    /// columns holding staged SQL. `columnTypes` are the types of `columns`, in the same order.
    init(
        columns: [String],
        copying copiedRows: [Row],
        absentColumns: [Set<Int>],
        expressionColumns: [Set<Int>],
        valueTypes: [[Int: String]] = [],
        columnTypes: [ColumnType] = [],
        projection: VisibleColumnProjection
    ) {
        var absentCells: [Int: Set<Int>] = [:]
        var expressionCells: [Int: Set<Int>] = [:]
        var types: [Int: [Int: String]] = [:]
        for index in copiedRows.indices {
            let absent = projection.absentColumns(absentColumns[safe: index] ?? [])
            if !absent.isEmpty { absentCells[index] = absent }
            let marked = projection.positions(of: expressionColumns[safe: index] ?? [])
            if !marked.isEmpty { expressionCells[index] = marked }
            let held = projection.values(byColumn: valueTypes[safe: index] ?? [:])
            if !held.isEmpty { types[index] = held }
        }
        var typedColumns: [Int: String] = [:]
        for column in Set(types.values.flatMap(\.keys)) {
            typedColumns[column] = columnTypes[safe: column]?.rawType
        }
        self.init(
            columns: columns,
            rows: copiedRows.map { projection.values(Array($0.values)) },
            absentCells: absentCells.isEmpty ? nil : absentCells,
            expressionCells: expressionCells.isEmpty ? nil : expressionCells,
            valueTypes: types.isEmpty ? nil : types,
            valueTypeColumns: typedColumns.isEmpty ? nil : typedColumns
        )
    }
}

/// A cell block the grid copied, each field as the grid held it.
///
/// The text alone loses two things a paste needs: a NULL copies as the text `NULL`, the same text a
/// stored `'NULL'` copies as, and a value holding a tab or a line break splits into extra fields.
struct GridCellsClipboardPayload: Codable, Equatable, Sendable {
    /// The text the copy wrote. A paste reads the fields only while the clipboard still holds it.
    let text: String
    /// The fields by line, in the order the copy wrote them, nil for a NULL.
    let fields: [[String?]]
    /// Line index to the fields in it holding SQL the grid staged.
    var expressionFields: [Int: Set<Int>]?
}

protocol ClipboardProvider {
    // Leaves nothing to paste, for a copy whose content is not ready yet, and gives the change count it left.
    func clear() -> Int
    func readText() -> String?
    func readGridRows() -> GridRowsClipboardPayload?
    func readGridCells() -> GridCellsClipboardPayload?
    func writeText(_ text: String)
    // A requirement, so a call on `ClipboardService.shared` reaches a provider's own concealed write.
    func writeSecretText(_ text: String)
    func writeCsv(_ csv: String)
    func writeImage(_ image: NSImage)
    func writeRows(tsv: String, html: String?, gridRows: GridRowsClipboardPayload)
    // The HTML and the private payload build only when a paste asks for that type, so a large row copy writes
    // its text and leaves the rest to a lazy pasteboard provider. A nil `lazyHTML` means this copy carries no
    // HTML, so the pasteboard never advertises the type it cannot fill.
    func writeRows(
        tsv: String,
        lazyHTML: (@Sendable () -> String?)?,
        lazyGridRows: @escaping @Sendable () -> GridRowsClipboardPayload?
    )
    func writeText(_ text: String, lazyGridRows: @escaping @Sendable () -> GridRowsClipboardPayload?)
    func writeCsv(_ csv: String, lazyGridRows: @escaping @Sendable () -> GridRowsClipboardPayload?)
    func writeCells(_ cells: GridCellsClipboardPayload)
    // Moves on every write, so a copy that built its text off the main actor can tell whether a newer copy landed first.
    var changeCount: Int { get }
    var hasText: Bool { get }
    var hasGridRows: Bool { get }
}

extension ClipboardProvider {
    // A provider that cannot mark text concealed still copies it rather than refusing.
    func writeSecretText(_ text: String) {
        writeText(text)
    }
}

struct NSPasteboardClipboardProvider: ClipboardProvider {
    private static let tsvType = NSPasteboard.PasteboardType("public.utf8-tab-separated-values-text")
    private static let csvType = NSPasteboard.PasteboardType("public.comma-separated-values-text")
    private static let gridRowsType = NSPasteboard.PasteboardType("com.TablePro.gridRows")
    private static let gridCellsType = NSPasteboard.PasteboardType("com.TablePro.gridCells")

    // Holds the one lazy provider the current clipboard reads from. AppKit asks it for the HTML and the private
    // payload when a paste wants them, so it has to outlive the copy call; the next copy replaces it. Written only
    // from the pasteboard writes below, which run on the main thread with the rest of NSPasteboard.
    nonisolated(unsafe) private static var retainedDataProvider: LazyPasteboardDataProvider?

    var changeCount: Int { NSPasteboard.general.changeCount }

    /// The convention clipboard managers watch for to keep an item out of their history.
    private static let concealedType = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")

    /// Resolves through `PasteboardTextReader` so a clipboard that carries text as HTML, RTF or a
    /// file URL still pastes. Reading `.string` alone returned nil for those and the caller had no
    /// way to tell that apart from an empty clipboard.
    func readText() -> String? {
        PasteboardTextReader.plainText()
    }

    func readGridRows() -> GridRowsClipboardPayload? {
        guard let data = NSPasteboard.general.data(forType: Self.gridRowsType) else { return nil }
        return GridRowsPasteboardCoding.decode(data)
    }

    func readGridCells() -> GridCellsClipboardPayload? {
        guard let data = NSPasteboard.general.data(forType: Self.gridCellsType) else { return nil }
        return try? JSONDecoder().decode(GridCellsClipboardPayload.self, from: data)
    }

    func clear() -> Int {
        NSPasteboard.general.clearContents()
    }

    func writeText(_ text: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(text, forType: .string)
        pb.setString(text, forType: NSPasteboard.PasteboardType(UTType.utf8PlainText.identifier))
    }

    func writeSecretText(_ text: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(text, forType: .string)
        pb.setString(text, forType: NSPasteboard.PasteboardType(UTType.utf8PlainText.identifier))
        pb.setString(text, forType: Self.concealedType)
    }

    func writeCsv(_ csv: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(csv, forType: .string)
        pb.setString(csv, forType: NSPasteboard.PasteboardType(UTType.utf8PlainText.identifier))
        pb.setString(csv, forType: Self.csvType)
    }

    /// An image goes on the pasteboard as an image, so it pastes into a document rather than
    /// arriving as the hex or the markup a plain copy of the same cell would give.
    func writeImage(_ image: NSImage) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.writeObjects([image])
    }

    func writeRows(tsv: String, html: String?, gridRows: GridRowsClipboardPayload) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(tsv, forType: .string)
        pb.setString(tsv, forType: Self.tsvType)
        if let html {
            pb.setString(html, forType: .html)
        }
        setGridRows(gridRows)
    }

    func writeRows(
        tsv: String,
        lazyHTML: (@Sendable () -> String?)?,
        lazyGridRows: @escaping @Sendable () -> GridRowsClipboardPayload?
    ) {
        var promises: [NSPasteboard.PasteboardType: @Sendable () -> Data?] = [
            Self.gridRowsType: { lazyGridRows().flatMap(GridRowsPasteboardCoding.encode) },
        ]
        // Advertise HTML only when this copy can fill it, so a reader that prefers HTML does not get an empty type.
        if let lazyHTML {
            promises[.html] = { lazyHTML().map { Data($0.utf8) } }
        }
        write(tsv, as: [Self.tsvType], promising: promises)
    }

    func writeText(_ text: String, lazyGridRows: @escaping @Sendable () -> GridRowsClipboardPayload?) {
        write(text, promising: [Self.gridRowsType: { lazyGridRows().flatMap(GridRowsPasteboardCoding.encode) }])
    }

    func writeCsv(_ csv: String, lazyGridRows: @escaping @Sendable () -> GridRowsClipboardPayload?) {
        write(
            csv,
            as: [Self.csvType],
            promising: [Self.gridRowsType: { lazyGridRows().flatMap(GridRowsPasteboardCoding.encode) }]
        )
    }

    // The text goes on at once, as plain text and as `types`. A promised type is built when a paste asks for it.
    private func write(
        _ text: String,
        as types: [NSPasteboard.PasteboardType] = [],
        promising promises: [NSPasteboard.PasteboardType: @Sendable () -> Data?]
    ) {
        let item = NSPasteboardItem()
        for type in [.string, NSPasteboard.PasteboardType(UTType.utf8PlainText.identifier)] + types {
            item.setString(text, forType: type)
        }
        let provider = LazyPasteboardDataProvider(promises)
        item.setDataProvider(provider, forTypes: Array(promises.keys))
        Self.retainedDataProvider = provider
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.writeObjects([item])
    }

    private func setGridRows(_ gridRows: GridRowsClipboardPayload) {
        if let data = GridRowsPasteboardCoding.encode(gridRows) {
            NSPasteboard.general.setData(data, forType: Self.gridRowsType)
        }
    }

    func writeCells(_ cells: GridCellsClipboardPayload) {
        write(cells.text, promising: [Self.gridCellsType: { try? JSONEncoder().encode(cells) }])
    }

    var hasText: Bool {
        PasteboardTextReader.hasText()
    }

    var hasGridRows: Bool {
        NSPasteboard.general.types?.contains(Self.gridRowsType) == true
    }
}

// Builds the types beside the text when AppKit asks for them, which is when a paste wants that type, so a copy that
// only pastes as text never pays for them.
final class LazyPasteboardDataProvider: NSObject, NSPasteboardItemDataProvider {
    private var promises: [NSPasteboard.PasteboardType: @Sendable () -> Data?]

    init(_ promises: [NSPasteboard.PasteboardType: @Sendable () -> Data?]) {
        self.promises = promises
    }

    func pasteboard(
        _ pasteboard: NSPasteboard?,
        item: NSPasteboardItem,
        provideDataForType type: NSPasteboard.PasteboardType
    ) {
        guard let data = promises[type]?() else { return }
        item.setData(data, forType: type)
    }

    // Another copy, here or in another app, replaced this one. The promises hold the copied rows, so they go too.
    func pasteboardFinishedWithDataProvider(_ pasteboard: NSPasteboard) {
        promises = [:]
    }
}

@MainActor
enum ClipboardService {
    static var shared: ClipboardProvider = NSPasteboardClipboardProvider()
}
