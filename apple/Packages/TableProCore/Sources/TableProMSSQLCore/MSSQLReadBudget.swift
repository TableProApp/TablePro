import Foundation

// What one request may keep across its result sets. The row that crosses the limit is kept, and no row after it.
public struct MSSQLReadBudget: Sendable, Equatable {
    private let byteLimit: Int?
    private var bytes = 0

    public init(byteLimit: Int?) {
        self.byteLimit = byteLimit
    }

    public var isSpent: Bool {
        byteLimit.map { bytes > $0 } ?? false
    }

    public mutating func keep(_ row: [MSSQLRawCell]) {
        guard byteLimit != nil else { return }
        bytes += MSSQLRowBytes.payload(of: row)
    }
}

// The rows a stream has read and not sent yet, full at a row count or a byte size, whichever comes first.
public struct MSSQLStreamBatchSize: Sendable, Equatable {
    private var rows = 0
    private var bytes = 0

    public init() {}

    public var isFull: Bool {
        rows >= MSSQLRowLimits.streamBatchSize || bytes >= MSSQLRowLimits.streamBatchBytes
    }

    public mutating func add(_ row: [MSSQLRawCell]) {
        rows += 1
        bytes += MSSQLRowBytes.held(by: row)
    }

    public mutating func reset() {
        rows = 0
        bytes = 0
    }
}

enum MSSQLRowBytes {
    // A row's array header and a cell's slot, as `PluginRowBatcher` counts them.
    private static let rowOverhead = 32
    private static let cellOverhead = 24

    static func payload(of row: [MSSQLRawCell]) -> Int {
        row.reduce(into: 0) { total, cell in
            switch cell {
            case .null: break
            case .string(let text): total += text.utf8.count
            case .bytes(let data): total += data.count
            }
        }
    }

    static func held(by row: [MSSQLRawCell]) -> Int {
        rowOverhead + row.count * cellOverhead + payload(of: row)
    }
}
