import Foundation

public enum InfluxResponseDecoder {
    // 3.x CSV keeps the statement's column order; its JSON drops null columns. CSV has no null, so an empty cell is one.
    public static func decodeV3CSV(_ data: Data) throws -> InfluxResultTable {
        var records = InfluxCSV.records(data)[...]
        guard let columns = records.popFirst() else { return .empty }
        try CellBudget.perByte(of: data).check(rows: records.count, columns: columns.count)
        let layout = V3Layout(columns: columns)
        return layout.table(records.map(layout.row))
    }

    // A 3.x CSV record as a row under its header. The stream maps records with this too, so a cell reads the same.
    struct V3Layout {
        let columns: [String]
        // Only `time` is inferred as a timestamp, so it is the one column whose zone-less values get a `Z`.
        private let timeColumns: [Int]

        init(columns: [String]) {
            self.columns = columns
            timeColumns = columns.indices.filter { columns[$0] == InfluxTypeName.timeColumn }
        }

        func row(_ record: [String]) -> [String?] {
            var row: [String?] = columns.indices.map { index in
                guard index < record.count, !record[index].isEmpty else { return nil }
                return record[index]
            }
            for index in timeColumns {
                row[index] = row[index].map(InfluxTypeName.normalizedTimestamp)
            }
            return row
        }

        func table(_ rows: [[String?]]) -> InfluxResultTable {
            let typeNames = columns.indices.map { index in
                InfluxTypeName.inferred(column: columns[index], values: rows.map { $0[index] })
            }
            return InfluxResultTable(columns: columns, typeNames: typeNames, rows: rows)
        }
    }

    // InfluxQL over `/query` (1.x and the 2.x compatibility API). Every series of every statement lands in one grid: a
    // GROUP BY tag set becomes leading tag columns, and a `name` column comes first when the series name varies.
    public static func decodeV1JSON(_ data: Data) throws -> InfluxResultTable {
        try v1Table(v1Series(data), budget: .sparse(of: data))
    }

    // Every series of every statement in a v1 body, or the error the server gave instead.
    static func v1Series(_ data: Data) throws -> [[String: Any]] {
        guard let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw InfluxError.malformedResponse(preview(of: data))
        }
        if let error = root["error"] as? String {
            throw InfluxError.query(error)
        }
        let results = root["results"] as? [[String: Any]] ?? []
        if let error = results.lazy.compactMap({ $0["error"] as? String }).first {
            throw InfluxError.query(error)
        }
        return results.flatMap { $0["series"] as? [[String: Any]] ?? [] }
    }

    static func v1Table(_ series: [[String: Any]], budget: CellBudget) throws -> InfluxResultTable {
        guard !series.isEmpty else { return .empty }

        let includesName = Set(series.compactMap { $0["name"] as? String }).count > 1
        var tagKeys: [String] = []
        var valueColumns: [String] = []
        var seen: Set<String> = []
        for item in series {
            for key in (item["tags"] as? [String: Any] ?? [:]).keys.sorted() where seen.insert("t:" + key).inserted {
                tagKeys.append(key)
            }
        }
        let tagSet = Set(tagKeys)
        for item in series {
            for column in item["columns"] as? [String] ?? [] where !tagSet.contains(column) {
                if seen.insert("v:" + column).inserted { valueColumns.append(column) }
            }
        }
        // `SHOW MEASUREMENTS; SHOW DATABASES` names both series and both value columns `name`.
        let taken = tagSet.union(valueColumns)
        let seriesColumn = ["name", "series"].first { !taken.contains($0) } ?? "series name"
        let columns = (includesName ? [seriesColumn] : []) + tagKeys + valueColumns
        let offset = includesName ? 1 : 0
        let position = Dictionary(
            (tagKeys + valueColumns).enumerated().map { ($1, $0 + offset) },
            uniquingKeysWith: { first, _ in first }
        )
        let tagRange = offset ..< offset + tagKeys.count
        let seriesValues = series.map { $0["values"] as? [[Any]] ?? [] }
        try budget.check(rows: seriesValues.reduce(0) { $0 + $1.count }, columns: columns.count)

        var rows: [[String?]] = []
        var jsonTypes = [String?](repeating: nil, count: columns.count)
        for (item, itemValues) in zip(series, seriesValues) {
            let targets = (item["columns"] as? [String] ?? []).map { position[$0] }
            let tags = item["tags"] as? [String: Any] ?? [:]
            let tagValues = tagKeys.map { text(tags[$0]) }
            for values in itemValues {
                var row = [String?](repeating: nil, count: columns.count)
                if includesName { row[0] = item["name"] as? String }
                for (index, value) in tagValues.enumerated() {
                    row[offset + index] = value
                }
                for (index, target) in targets.enumerated() where index < values.count {
                    guard let target else { continue }
                    row[target] = text(values[index])
                    if jsonTypes[target] == nil { jsonTypes[target] = typeName(of: values[index]) }
                }
                rows.append(row)
            }
        }
        let typeNames = columns.indices.map { index -> String in
            if columns[index] == InfluxTypeName.timeColumn { return InfluxTypeName.timestamp }
            if tagRange.contains(index) { return InfluxTypeName.tag }
            return jsonTypes[index] ?? InfluxTypeName.string
        }
        return InfluxResultTable(columns: columns, typeNames: typeNames, rows: rows)
    }

    // Flux annotated CSV: each table brings its own header. The grid gets the union of headers in first-seen order,
    // without the empty annotation column and `result`.
    public static func decodeFluxCSV(_ data: Data) throws -> InfluxResultTable {
        let budget = CellBudget.sparse(of: data)
        var table = FluxTable()
        for record in InfluxCSV.records(data) {
            if let row = try table.row(of: record, budget: budget) {
                table.keep(row)
            }
        }
        return try table.finish(budget: budget)
    }

    // A Flux body's tables as their records arrive, so a stream builds the grid the collected read does.
    struct FluxTable {
        private var columns: [String] = []
        private var typeNames: [String] = []
        private var position: [String: Int] = [:]
        private(set) var rows: [[String?]] = []
        private var datatypes: [String] = []
        private var header: [String]?
        private var targets: [Int?] = []
        private var width = 0

        // The data row a record holds, not yet kept. Nil for an annotation, a header or the blank line between tables.
        mutating func row(of record: [String], budget: CellBudget) throws -> [String?]? {
            if record == [""] {
                datatypes = []
                header = nil
                return nil
            }
            if let first = record.first, first.hasPrefix("#") {
                if first == "#datatype" { datatypes = record }
                return nil
            }
            guard let currentHeader = header else {
                header = record
                if InfluxResponseDecoder.isFluxErrorHeader(record) {
                    targets = []
                    return nil
                }
                targets = record.indices.map { index -> Int? in
                    let column = record[index]
                    guard InfluxResponseDecoder.keepsFluxColumn(column, index: index) else { return nil }
                    if let existing = position[column] { return existing }
                    position[column] = columns.count
                    columns.append(column)
                    typeNames.append(InfluxResponseDecoder.fluxTypeName(index < datatypes.count ? datatypes[index] : ""))
                    return columns.count - 1
                }
                // A row is only as wide as its own table; the grid pads it once every header is known.
                width = (targets.compactMap { $0 }.max() ?? -1) + 1
                return nil
            }
            if InfluxResponseDecoder.isFluxErrorHeader(currentHeader) {
                throw InfluxError.query(record.count > 1 ? record[1] : "Flux error")
            }
            try budget.check(rows: rows.count + 1, columns: columns.count)
            var row = [String?](repeating: nil, count: width)
            for (index, target) in targets.enumerated() where index < record.count {
                guard let target else { continue }
                row[target] = record[index].isEmpty ? nil : record[index]
            }
            return row
        }

        mutating func keep(_ row: [String?]) {
            rows.append(row)
        }

        func finish(budget: CellBudget) throws -> InfluxResultTable {
            try budget.check(rows: rows.count, columns: columns.count)
            var padded = rows
            for index in padded.indices where padded[index].count < columns.count {
                padded[index] += [String?](repeating: nil, count: columns.count - padded[index].count)
            }
            return InfluxResultTable(columns: columns, typeNames: typeNames, rows: padded)
        }
    }

    // Rows are as wide as every header together, so a short record costs more cells than bytes.
    struct CellBudget {
        let limit: Int

        // Every v3 CSV row carries every column, a byte per cell at least: 16 cells per byte, or a million at any size.
        static func perByte(of data: Data) -> CellBudget {
            perByte(bytes: data.count)
        }

        static func perByte(bytes: Int) -> CellBudget {
            let (scaled, overflow) = bytes.multipliedReportingOverflow(by: 16)
            return CellBudget(limit: overflow ? .max : max(scaled, 1 << 20))
        }

        // v1 JSON and Flux widen each series to every series' columns, so a real result can fill far more cells than
        // bytes: 300 measurements of 10 fields fill 9 million from 460 KB. 32 million empty cells take about 512 MB,
        // and a large result whose rows are full still gets 16 cells per byte.
        static func sparse(of data: Data) -> CellBudget {
            sparse(bytes: data.count)
        }

        static func sparse(bytes: Int) -> CellBudget {
            CellBudget(limit: max(perByte(bytes: bytes).limit, 32 << 20))
        }

        func check(rows: Int, columns: Int) throws {
            let (cells, overflow) = rows.multipliedReportingOverflow(by: columns)
            guard overflow || cells > limit else { return }
            throw InfluxError.malformedResponse(String(localized: "the result has far more columns than its rows fill"))
        }
    }

    private static func isFluxErrorHeader(_ header: [String]) -> Bool {
        header.dropFirst().elementsEqual(["error", "reference"])
    }

    private static func keepsFluxColumn(_ column: String, index: Int) -> Bool {
        !(index == 0 && column.isEmpty) && column != "result"
    }

    static func fluxTypeName(_ annotation: String) -> String {
        switch annotation {
        case "dateTime:RFC3339", "dateTime:RFC3339Nano": return InfluxTypeName.timestamp
        case "long": return InfluxTypeName.integer
        case "unsignedLong": return InfluxTypeName.unsigned
        case "double": return InfluxTypeName.float
        case "boolean": return InfluxTypeName.boolean
        case "duration": return InfluxTypeName.duration
        case "base64Binary": return InfluxTypeName.binary
        default: return InfluxTypeName.string
        }
    }

    // `{"message": ...}` on 2.x, `{"error": ...}` on 1.x and some 3.x paths, plain text on others.
    public static func errorMessage(from data: Data) -> String {
        if let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            for key in ["message", "error", "data"] {
                if let message = object[key] as? String, !message.isEmpty { return message }
            }
        }
        let text = String(decoding: data.prefix(2_000), as: UTF8.self) // swiftlint:disable:this optional_data_string_conversion
        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func preview(of data: Data) -> String {
        String(decoding: data.prefix(200), as: UTF8.self) // swiftlint:disable:this optional_data_string_conversion
    }

    static func text(_ value: Any?) -> String? {
        switch value {
        case nil, is NSNull:
            return nil
        case let string as String:
            return string
        case let number as NSNumber:
            if CFGetTypeID(number) == CFBooleanGetTypeID() {
                return number.boolValue ? "true" : "false"
            }
            return number.stringValue
        case let other?:
            if JSONSerialization.isValidJSONObject(other),
               let data = try? JSONSerialization.data(withJSONObject: other, options: [.sortedKeys]) {
                return String(bytes: data, encoding: .utf8)
            }
            return "\(other)"
        }
    }

    static func typeName(of value: Any) -> String? {
        switch value {
        case is NSNull:
            return nil
        case is String:
            return InfluxTypeName.string
        case let number as NSNumber:
            if CFGetTypeID(number) == CFBooleanGetTypeID() { return InfluxTypeName.boolean }
            return CFNumberIsFloatType(number) ? InfluxTypeName.float : InfluxTypeName.integer
        default:
            return InfluxTypeName.string
        }
    }
}
