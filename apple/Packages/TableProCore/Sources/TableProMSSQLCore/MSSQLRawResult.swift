import Foundation

public struct MSSQLColumnDescriptor: Sendable, Equatable {
    public let name: String
    public let type: MSSQLColumnType

    public init(name: String, type: MSSQLColumnType) {
        self.name = name
        self.type = type
    }
}

public enum MSSQLRawCell: Sendable, Equatable {
    case null
    case string(String)
    case bytes(Data)

    public var stringValue: String? {
        switch self {
        case .null: return nil
        case .string(let s): return s
        case .bytes(let d): return String(data: d, encoding: .utf8)
        }
    }
}

public struct MSSQLRawResult: Sendable {
    public let columns: [MSSQLColumnDescriptor]
    public let rows: [[MSSQLRawCell]]
    public let affectedRows: Int
    public let isTruncated: Bool

    /// Result sets the request returned after this one, which a single-result call reads past and does not keep.
    public let resultSetsNotShown: Int

    // The base type each sql_variant value holds, by column index, one entry per row.
    public let variantTypes: [Int: [String?]]

    public init(
        columns: [MSSQLColumnDescriptor],
        rows: [[MSSQLRawCell]],
        affectedRows: Int,
        isTruncated: Bool,
        resultSetsNotShown: Int = 0,
        variantTypes: [Int: [String?]] = [:]
    ) {
        self.columns = columns
        self.rows = rows
        self.affectedRows = affectedRows
        self.isTruncated = isTruncated
        self.resultSetsNotShown = resultSetsNotShown
        self.variantTypes = variantTypes
    }
}

public enum MSSQLStreamElement: Sendable {
    // `variantTypes` gives the added column each sql_variant column's base types arrive in, by that column's index. Empty
    // unless the read asked for them.
    case header(columns: [MSSQLColumnDescriptor], variantTypes: [Int: Int])
    case rows([[MSSQLRawCell]])
    case affectedRows(Int)
}
