import Foundation

struct TableMetadata: Equatable {
    let tableName: String
    let dataSize: Int64?
    let indexSize: Int64?
    let totalSize: Int64?
    let avgRowLength: Int64?
    let rowCount: Int64?
    let comment: String?
    // The table's own storage engine or access method (InnoDB, MergeTree, heap), never the product's name.
    let engine: String?
    let collation: String?
    let createTime: Date?
    let updateTime: Date?
    var owner: String?

    // Only what the engine reported: SQLite and others give no size for one table.
    var reportedSizes: [(label: String, value: String)] {
        [
            (String(localized: "Data"), dataSize),
            (String(localized: "Indexes"), indexSize),
            (String(localized: "Total"), totalSize)
        ].compactMap { label, bytes in
            bytes.map { (label: label, value: Self.formatSize($0)) }
        }
    }

    static func formatSize(_ bytes: Int64) -> String {
        if bytes == 0 { return "0 B" }

        let units = ["B", "KB", "MB", "GB", "TB"]
        let exponent = min(Int(log(Double(bytes)) / log(1_024)), units.count - 1)
        let size = Double(bytes) / pow(1_024, Double(exponent))

        if exponent == 0 {
            return "\(bytes) B"
        } else {
            return String(format: "%.1f %@", size, units[exponent])
        }
    }
}
