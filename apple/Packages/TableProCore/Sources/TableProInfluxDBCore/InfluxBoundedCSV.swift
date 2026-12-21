import Foundation

// A 3.x CSV body read only until its rows pass a row or byte limit. Each row reads as `decodeV3CSV` gives it, the row
// that crosses the byte limit is the last one, and the types come from the rows kept.
public struct InfluxBoundedCSV {
    public private(set) var isFull = false

    private let rowLimit: Int
    private let byteLimit: Int
    private var csv = InfluxCSV.Reader()
    private var layout: InfluxResponseDecoder.V3Layout?
    private var rows: [[String?]] = []
    private var rowBytes = 0
    private var bytesRead = 0
    private var rowsRead = 0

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
        return layout?.table(rows) ?? .empty
    }

    private mutating func keep(_ records: [[String]]) throws {
        var records = records[...]
        if layout == nil, let columns = records.popFirst() {
            layout = InfluxResponseDecoder.V3Layout(columns: columns)
        }
        guard let layout, !records.isEmpty else { return }
        rowsRead += records.count
        try InfluxResponseDecoder.CellBudget.perByte(bytes: bytesRead).check(rows: rowsRead, columns: layout.columns.count)
        for record in records {
            // Only a row past the limit tells a cut result from one that ends on it.
            guard rows.count < rowLimit else {
                isFull = true
                return
            }
            let row = layout.row(record)
            rows.append(row)
            rowBytes += row.reduce(0) { $0 + ($1?.utf8.count ?? 0) }
            if rowBytes > byteLimit {
                isFull = true
                return
            }
        }
    }
}
