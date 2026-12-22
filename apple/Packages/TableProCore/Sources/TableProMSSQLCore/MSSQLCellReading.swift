import Foundation

public enum MSSQLCellReading: Equatable, Sendable {
    case null
    case bytes
    case emptyText
    case text

    // `dbdatlen` is 0 for NULL and for an empty value alike. Only a missing `dbdata` pointer is NULL. A sql_variant's
    // `dbdata` is the struct describing its value, which `dbconvert` misreads (a crash or a copy of process memory).
    public init(type: MSSQLColumnType, hasData: Bool, length: Int) {
        guard hasData, type != .sqlVariant else {
            self = .null
            return
        }
        if type.isBinary {
            self = .bytes
        } else {
            self = length > 0 ? .text : .emptyText
        }
    }

    // `held` is the type `dbvarianttype` reports for the row, nil for a NULL. An empty variant has no `dbdata` pointer.
    public init(variantHolding held: MSSQLColumnType?, length: Int) {
        guard let held else {
            self = .null
            return
        }
        self.init(type: held, hasData: true, length: length)
    }
}
