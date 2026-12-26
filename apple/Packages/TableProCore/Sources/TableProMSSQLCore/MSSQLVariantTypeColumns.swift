import Foundation

// The base types a result's sql_variant values hold, gathered row by row beside the rows, or added to them as columns of
// their own.
public struct MSSQLVariantTypeColumns: Sendable {
    public private(set) var byColumn: [Int: [String?]]
    private let columns: [Int]
    // Most rows share a few types, so each text is kept once.
    private var known: Set<String> = []

    public init(columns: [Int]) {
        self.columns = columns
        byColumn = Dictionary(uniqueKeysWithValues: columns.map { ($0, []) })
    }

    public mutating func append(_ type: (_ column: Int) -> String?) {
        for column in columns {
            byColumn[column]?.append(type(column).map { known.insert($0).memberAfterInsert })
        }
    }

    // The added columns are a sql_variant's too, so a masking rule that hides columns by type hides them.
    public func header(addedTo descriptors: [MSSQLColumnDescriptor]) -> MSSQLStreamElement {
        .header(
            columns: descriptors + columns.indices.map {
                MSSQLColumnDescriptor(name: "tablepro_variant_\($0 + 1)", type: .sqlVariant)
            },
            variantTypes: Dictionary(uniqueKeysWithValues: columns.enumerated().map { ($1, descriptors.count + $0) })
        )
    }
}
