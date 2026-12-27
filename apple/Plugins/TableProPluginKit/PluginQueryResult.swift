import Foundation

public struct PluginQueryResult: Codable, Sendable {
    public let columns: [String]
    public let columnTypeNames: [String]
    public let rows: [[PluginCellValue]]
    public let rowsAffected: Int
    public let executionTime: TimeInterval
    public let isTruncated: Bool
    public let statusMessage: String?
    public let columnMeta: [PluginColumnInfo]?
    public let timing: PluginQueryTiming

    /// For each row, text the driver that produced the result can find that row by again, or nil
    /// for a row it cannot. The host never reads it and only hands a row's locator back to the
    /// same driver, which is how a document store edits a document the grid shows only as display
    /// text. Nil when the driver keeps none. Set after construction, so every published initializer
    /// keeps its signature.
    public var rowLocators: [String?]?
    /// The cells whose row has no field for the column at all, as row index to column indices. A
    /// document store sets it, because a missing field and a field holding null both read `.null`.
    public var absentCells: [Int: Set<Int>]?
    public var exportDocuments: [PluginExportDocument]?
    // Per column, nil where the column is an expression or the driver cannot vouch for what it reads. Nil when the
    // driver reports no origins; the host then masks every unknown column on a connection with masking rules.
    public var columnOrigins: [PluginColumnOrigin?]?
    // For a column whose values each have a type of their own, such as SQL Server's sql_variant: by column index, one
    // entry per row, nil for a row whose type the driver cannot say. The text is the driver's own. The host hands it back
    // with the value, to `literal(for:valueType:)` or in `PluginRowChange.valueTypes`.
    public var valueTypes: [Int: [String?]]?
    // The name of a column holding a value the driver could not read. Its cell is empty, and the host refuses to write
    // the rows to a file, where empty would pass for the value.
    public var unreadableColumn: String?

    public init(
        columns: [String],
        columnTypeNames: [String],
        rows: [[PluginCellValue]],
        rowsAffected: Int,
        timing: PluginQueryTiming,
        isTruncated: Bool = false,
        statusMessage: String? = nil,
        columnMeta: [PluginColumnInfo]? = nil
    ) {
        self.columns = columns
        self.columnTypeNames = columnTypeNames
        self.rows = rows
        self.rowsAffected = rowsAffected
        self.executionTime = timing.total
        self.isTruncated = isTruncated
        self.statusMessage = statusMessage
        self.columnMeta = columnMeta
        self.timing = timing
    }

    /// Kept at its exact published signature. Adding `timing:` to it would replace its mangled
    /// symbol and every already-built plugin would fail to load, which is what shipping a defaulted
    /// `columnMeta:` parameter on this initializer did in 0.49.0.
    @_disfavoredOverload
    public init(
        columns: [String],
        columnTypeNames: [String],
        rows: [[PluginCellValue]],
        rowsAffected: Int,
        executionTime: TimeInterval,
        isTruncated: Bool = false,
        statusMessage: String? = nil,
        columnMeta: [PluginColumnInfo]? = nil
    ) {
        self.init(
            columns: columns,
            columnTypeNames: columnTypeNames,
            rows: rows,
            rowsAffected: rowsAffected,
            timing: PluginQueryTiming(total: executionTime),
            isTruncated: isTruncated,
            statusMessage: statusMessage,
            columnMeta: columnMeta
        )
    }

    @_disfavoredOverload
    public init(
        columns: [String],
        columnTypeNames: [String],
        rows: [[PluginCellValue]],
        rowsAffected: Int,
        executionTime: TimeInterval,
        isTruncated: Bool,
        statusMessage: String?
    ) {
        self.init(
            columns: columns,
            columnTypeNames: columnTypeNames,
            rows: rows,
            rowsAffected: rowsAffected,
            timing: PluginQueryTiming(total: executionTime),
            isTruncated: isTruncated,
            statusMessage: statusMessage,
            columnMeta: nil
        )
    }

    /// A result decoded from a release that predates the split carries only the elapsed number, so
    /// the timing is rebuilt from it rather than failing to decode.
    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        columns = try container.decode([String].self, forKey: .columns)
        columnTypeNames = try container.decode([String].self, forKey: .columnTypeNames)
        rows = try container.decode([[PluginCellValue]].self, forKey: .rows)
        rowsAffected = try container.decode(Int.self, forKey: .rowsAffected)
        executionTime = try container.decode(TimeInterval.self, forKey: .executionTime)
        isTruncated = try container.decode(Bool.self, forKey: .isTruncated)
        statusMessage = try container.decodeIfPresent(String.self, forKey: .statusMessage)
        columnMeta = try container.decodeIfPresent([PluginColumnInfo].self, forKey: .columnMeta)
        timing = try container.decodeIfPresent(PluginQueryTiming.self, forKey: .timing)
            ?? PluginQueryTiming(total: executionTime)
        rowLocators = try container.decodeIfPresent([String?].self, forKey: .rowLocators)
        absentCells = try container.decodeIfPresent([Int: Set<Int>].self, forKey: .absentCells)
        exportDocuments = try container.decodeIfPresent([PluginExportDocument].self, forKey: .exportDocuments)
        columnOrigins = try container.decodeIfPresent([PluginColumnOrigin?].self, forKey: .columnOrigins)
        valueTypes = try container.decodeIfPresent([Int: [String?]].self, forKey: .valueTypes)
        unreadableColumn = try container.decodeIfPresent(String.self, forKey: .unreadableColumn)
    }

    public static let empty = PluginQueryResult(
        columns: [],
        columnTypeNames: [],
        rows: [],
        rowsAffected: 0,
        timing: PluginQueryTiming(total: 0)
    )
}
