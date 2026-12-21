import Foundation

// Groups decoded rows into stream elements, so a long read pays its stream hops once per batch rather than once per row.
public struct OracleRowBatcher: Sendable {
    public static let batchRows = 5_000
    // A row of large LOBs ends its batch by size, so one batch never holds gigabytes.
    static let batchBytes = 1 << 20

    private let rowsPerBatch: Int
    // The rows a capped reader takes before it stops. The batch that completes them goes out at once, so the reader
    // never waits on rows past its cap.
    private let rowBudget: Int?
    private let byteLimit: Int?
    private var delivered = 0
    private var bytes = 0
    private var pending: [[OracleRawCell]] = []
    private var pendingBytes = 0

    public init(rowsPerBatch: Int, rowBudget: Int? = nil, byteLimit: Int? = nil) {
        self.rowsPerBatch = max(1, rowsPerBatch)
        self.rowBudget = rowBudget.map { max(1, $0) }
        self.byteLimit = byteLimit
    }

    var expectedRows: Int? { rowBudget }

    // True once a row crossed the byte limit. That row is the last one the reader wants.
    public var isSpent: Bool {
        byteLimit.map { bytes > $0 } ?? false
    }

    public mutating func append(_ row: [OracleRawCell]) -> [[OracleRawCell]]? {
        if pending.isEmpty, delivered > 0 { pending.reserveCapacity(nextBatchCapacity) }
        pending.append(row)
        let payload = Self.payload(of: row)
        bytes += payload
        pendingBytes += Self.rowOverhead + row.count * Self.cellOverhead + payload
        // The first row goes out alone, since a reader times it as the moment the server began to answer.
        let isFirstRow = delivered == 0
        guard isFirstRow || pending.count >= rowsPerBatch || rowBudget == delivered + pending.count
            || pendingBytes >= Self.batchBytes || isSpent
        else { return nil }
        return take()
    }

    public mutating func remainder() -> [[OracleRawCell]]? {
        pending.isEmpty ? nil : take()
    }

    private var nextBatchCapacity: Int {
        guard let rowBudget, rowBudget > delivered else { return rowsPerBatch }
        return min(rowsPerBatch, rowBudget - delivered)
    }

    private mutating func take() -> [[OracleRawCell]] {
        let batch = pending
        delivered += batch.count
        pending = []
        pendingBytes = 0
        return batch
    }

    // A row's array header and a cell's slot, as `PluginRowBatcher` counts them.
    private static let rowOverhead = 32
    private static let cellOverhead = 24

    private static func payload(of row: [OracleRawCell]) -> Int {
        row.reduce(into: 0) { total, cell in
            switch cell {
            case .null: break
            case .string(let text): total += text.utf8.count
            case .bytes(let data): total += data.count
            }
        }
    }
}
