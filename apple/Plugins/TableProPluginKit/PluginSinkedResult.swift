import Foundation

// What a sink-filled user query returns: the result's shape and run, without its rows, which went into the sink (the
// #4523 column-batch sink). A driver that fills a sink has no per-row document metadata (locators, absent fields,
// export documents) to carry, so this holds none; a driver that would keeps the frozen `[[PluginCellValue]]` path.
public struct PluginSinkedResult: Sendable {
    public let columns: [String]
    public let columnTypeNames: [String]
    public let rowsAffected: Int
    public let timing: PluginQueryTiming
    public let isTruncated: Bool
    public let statusMessage: String?
    public let columnMeta: [PluginColumnInfo]?
    // Per column, where the driver can vouch for what it reads; see `PluginQueryResult.columnOrigins`.
    public var columnOrigins: [PluginColumnOrigin?]?
    // One entry per row the sink took; see `PluginQueryResult.valueTypes`.
    public var valueTypes: [Int: [String?]]?

    public init(
        columns: [String],
        columnTypeNames: [String],
        rowsAffected: Int,
        timing: PluginQueryTiming,
        isTruncated: Bool = false,
        statusMessage: String? = nil,
        columnMeta: [PluginColumnInfo]? = nil,
        columnOrigins: [PluginColumnOrigin?]? = nil
    ) {
        self.columns = columns
        self.columnTypeNames = columnTypeNames
        self.rowsAffected = rowsAffected
        self.timing = timing
        self.isTruncated = isTruncated
        self.statusMessage = statusMessage
        self.columnMeta = columnMeta
        self.columnOrigins = columnOrigins
    }

    // The shape and run of a `PluginQueryResult` whose rows a sink already took, for the default sink path.
    public init(from result: PluginQueryResult) {
        self.init(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rowsAffected: result.rowsAffected,
            timing: result.timing,
            isTruncated: result.isTruncated,
            statusMessage: result.statusMessage,
            columnMeta: result.columnMeta,
            columnOrigins: result.columnOrigins
        )
        valueTypes = result.valueTypes
    }
}
