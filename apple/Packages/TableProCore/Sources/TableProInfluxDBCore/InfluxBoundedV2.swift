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

// A 2.x InfluxQL body asked for with `chunked=true`, one JSON object per line, read only until its rows pass a row or
// byte limit. The series kept are decoded together once the read ends, so the grid is the one `decodeV1JSON` builds
// from those rows. While reading, a row is measured by its tag and field values alone: a series name column, which
// only the whole result decides on, never makes the read stop early. `finish` measures the grid again with it.
public struct InfluxBoundedV1Chunks {
    public private(set) var isFull = false

    private let rowLimit: Int
    private let byteLimit: Int
    private var lines = InfluxJSONLines()
    private var series: [[String: Any]] = []
    private var rows = 0
    private var rowBytes = 0
    private var bytesRead = 0

    public init(rowLimit: Int, byteLimit: Int) {
        self.rowLimit = rowLimit
        self.byteLimit = byteLimit
    }

    public mutating func consume(_ chunk: Data) throws {
        guard !isFull else { return }
        bytesRead += chunk.count
        for line in lines.consume(chunk) {
            try keep(line)
            if isFull { return }
        }
    }

    public mutating func finish() throws -> InfluxResultTable {
        if !isFull, let line = lines.finish() { try keep(line) }
        var table = try InfluxResponseDecoder.v1Table(series, budget: .sparse(bytes: bytesRead))
        var bytes = 0
        for index in table.rows.indices {
            bytes += table.rows[index].reduce(0) { $0 + ($1?.utf8.count ?? 0) }
            guard bytes > byteLimit else { continue }
            table.rows.removeSubrange((index + 1)...)
            isFull = true
            break
        }
        return table
    }

    private mutating func keep(_ line: Data) throws {
        for item in try InfluxResponseDecoder.v1Series(line) {
            let values = item["values"] as? [[Any]] ?? []
            let tags = item["tags"] as? [String: Any] ?? [:]
            let tagBytes = tags.values.reduce(0) { $0 + (InfluxResponseDecoder.text($1)?.utf8.count ?? 0) }
            var kept = 0
            for value in values {
                guard rows < rowLimit else {
                    isFull = true
                    break
                }
                rows += 1
                kept += 1
                rowBytes += value.reduce(tagBytes) { $0 + (InfluxResponseDecoder.text($1)?.utf8.count ?? 0) }
                if rowBytes > byteLimit {
                    isFull = true
                    break
                }
            }
            if kept > 0 || values.isEmpty {
                var part = item
                if kept < values.count { part["values"] = Array(values.prefix(kept)) }
                series.append(part)
            }
            if isFull { return }
        }
    }
}
