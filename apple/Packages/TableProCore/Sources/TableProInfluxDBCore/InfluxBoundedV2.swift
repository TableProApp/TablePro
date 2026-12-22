import Foundation

// A 2.x Flux body read only until its rows pass a row or byte limit. Each table's header widens the grid as it
// arrives, so the columns are those of the tables read, and each row reads as `decodeFluxCSV` gives it.
public struct InfluxBoundedFluxCSV {
    public private(set) var isFull = false

    private let rowLimit: Int
    private let byteLimit: Int
    private var csv = InfluxCSV.Reader()
    private var table = InfluxResponseDecoder.FluxTable()
    private var rowBytes = 0
    private var bytesRead = 0

    public init(rowLimit: Int, byteLimit: Int) {
        self.rowLimit = rowLimit
        self.byteLimit = byteLimit
    }

    public mutating func consume(_ chunk: Data) throws {
        guard !isFull else { return }
        bytesRead += chunk.count
        csv.read(chunk)
        try keep(csv.drain())
    }

    public mutating func finish() throws -> InfluxResultTable {
        if !isFull { try keep(csv.finish()) }
        return try table.finish(budget: .sparse(bytes: bytesRead))
    }

    private mutating func keep(_ records: [[String]]) throws {
        let budget = InfluxResponseDecoder.CellBudget.sparse(bytes: bytesRead)
        for record in records {
            guard let row = try table.row(of: record, budget: budget) else { continue }
            // Only a row past the limit tells a cut result from one that ends on it.
            guard table.rows.count < rowLimit else {
                isFull = true
                return
            }
            table.keep(row)
            rowBytes += row.reduce(0) { $0 + ($1?.utf8.count ?? 0) }
            if rowBytes > byteLimit {
                isFull = true
                return
            }
        }
    }
}
