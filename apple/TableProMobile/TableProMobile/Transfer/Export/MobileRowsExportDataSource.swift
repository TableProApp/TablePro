import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProSQLGrammar

// Rows the app already holds whole: selected rows with no key to read them again by, or a result its statement cannot
// be run a second time for.
nonisolated struct ExportRowSet: Sendable {
    let columns: [String]
    let columnTypeNames: [String]
    let rows: [[PluginCellValue]]
    // Per row, as `Row.valueTypes`; empty when no value has a type of its own.
    let valueTypes: [[Int: String]]
    // Left out of an INSERT, which cannot set them.
    let generatedColumns: Set<CatalogName>

    init(columns: [String], columnTypeNames: [String], rows: [[PluginCellValue]]) {
        valueTypes = []
        generatedColumns = []
        self.columns = columns
        self.columnTypeNames = columnTypeNames
        self.rows = rows
    }

    // A cut or binary cell holds only a preview here, and a file must not pass one off as the value.
    init(
        columns: [ColumnInfo],
        cells: [[Cell]],
        valueTypes: [[Int: String]] = [],
        generatedColumns: Set<CatalogName> = []
    ) throws(ClipboardExporter.IncompleteValues) {
        let incomplete = ClipboardExporter.incompleteColumns(columns: columns, rows: cells)
        guard incomplete.isEmpty else { throw ClipboardExporter.IncompleteValues(columns: incomplete) }
        self.columns = columns.map(\.name)
        self.columnTypeNames = columns.map(\.typeName)
        self.generatedColumns = generatedColumns
        self.valueTypes = valueTypes.contains { !$0.isEmpty } ? valueTypes : []
        self.rows = cells.map { row in
            columns.indices.map { index -> PluginCellValue in
                guard index < row.count, case .text(let value) = row[index] else { return .null }
                return .text(value)
            }
        }
    }

    var count: Int { rows.count }

    // The rows ending with the types of their values, a column for each column that has some.
    func addingValueTypes() -> (rows: ExportRowSet, typeColumns: [Int: Int]) {
        let typed = Set(valueTypes.lazy.flatMap(\.keys)).sorted()
        let added = ExportRowSet(
            columns: columns + typed.indices.map { "tablepro_value_type_\($0 + 1)" },
            columnTypeNames: columnTypeNames + typed.map { columnTypeNames[safe: $0] ?? "" },
            rows: rows.enumerated().map { index, row in
                row + typed.map { valueTypes[safe: index]?[$0].map(PluginCellValue.text) ?? .null }
            }
        )
        return (added, Dictionary(uniqueKeysWithValues: typed.enumerated().map { ($1, columns.count + $0) }))
    }
}

nonisolated final class MobileRowsExportDataSource: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId: String
    let lexicalFeatures: SQLLexicalFeatures

    private let rowSet: ExportRowSet
    private let databaseType: DatabaseType
    private let sessionDriver: (any DatabaseDriver)?
    private let unreadableText: UnreadableTextTally

    private static let rowsPerElement = 500

    init(
        rows: ExportRowSet,
        databaseType: DatabaseType,
        sessionDriver: (any DatabaseDriver)?,
        unreadableText: UnreadableTextTally = UnreadableTextTally(holdsUnreadableText: nil)
    ) {
        self.rowSet = rows
        self.unreadableText = unreadableText
        self.databaseType = databaseType
        self.sessionDriver = sessionDriver
        self.databaseTypeId = databaseType.rawValue
        self.lexicalFeatures = SQLLexicalReadings.resolve(
            databaseTypeId: databaseType.rawValue, declared: nil, session: sessionDriver?.settledLexicalFacts
        ).execution.pluginFeatures
    }

    // Pulled a slice at a time, so a writer that stops early never formats the rest.
    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamed(rowSet, typeColumns: nil, table: table, leavingOut: [])
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard object.readsValueTypes, !rowSet.valueTypes.isEmpty else {
            return streamed(rowSet, typeColumns: nil, table: object.name, leavingOut: object.unwrittenColumns)
        }
        let typed = rowSet.addingValueTypes()
        return streamed(
            typed.rows, typeColumns: typed.typeColumns, table: object.name, leavingOut: object.unwrittenColumns
        )
    }

    private func streamed(
        _ rowSet: ExportRowSet,
        typeColumns: [Int: Int]?,
        table: String,
        leavingOut unwritten: [String]
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let cursor = RowSliceCursor(total: rowSet.rows.count, sliceSize: Self.rowsPerElement)
        let rows = AsyncThrowingStream<PluginStreamElement, Error>(unfolding: {
            switch cursor.next() {
            case nil:
                return nil
            case .header:
                var header = PluginStreamHeader(
                    columns: rowSet.columns,
                    columnTypeNames: rowSet.columnTypeNames,
                    estimatedRowCount: rowSet.rows.count
                )
                header.valueTypeColumns = typeColumns
                return .header(header)
            case .rows(let range):
                return .rows(Array(rowSet.rows[range]))
            }
        })
        return unreadableText.counting(
            rows, table: table, rewriteFor: UnreadableTextTally.leavingOut(unwritten, then: nil)
        )
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? {
        rowSet.rows.count
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        zip(rowSet.columns, rowSet.columnTypeNames).filter { rowSet.generatedColumns.contains(CatalogName($0.0)) }.map {
            PluginColumnInfo(name: $0.0, dataType: $0.1, isGenerated: true)
        }
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        ""
    }

    // Held rows have no session to snapshot, so a format's BEGIN or COMMIT passes as a no-op.
    func execute(query: String) async throws -> PluginQueryResult {
        guard ExportSnapshotStatements.isTransactionStatement(query) else {
            throw PluginExportError.exportFailed(String(localized: "These rows are not read from the database again."))
        }
        return ExportSnapshotStatements.noResult
    }

    func quoteIdentifier(_ identifier: String) -> String {
        SQLBuilder.quoteIdentifier(identifier, for: databaseType)
    }

    func escapeStringLiteral(_ value: String) -> String {
        ClipboardExporter.literalBody(value, databaseType: databaseType, driver: sessionDriver)
    }
}

// Hands out the header first, then one row range per pull.
nonisolated final class RowSliceCursor: @unchecked Sendable {
    nonisolated enum Pull: Equatable {
        case header
        case rows(Range<Int>)
    }

    private let lock = NSLock()
    private let total: Int
    private let sliceSize: Int
    private var sentHeader = false
    private var start = 0

    init(total: Int, sliceSize: Int) {
        self.total = total
        self.sliceSize = max(1, sliceSize)
    }

    func next() -> Pull? {
        lock.withLock {
            guard sentHeader else {
                sentHeader = true
                return .header
            }
            guard start < total else { return nil }
            let range = start..<min(start + sliceSize, total)
            start = range.upperBound
            return .rows(range)
        }
    }
}
