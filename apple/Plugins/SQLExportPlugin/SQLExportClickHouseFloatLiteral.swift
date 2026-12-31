import Foundation
import TableProPluginKit

// Before 26.7 ClickHouse reads some floats in SQL as the one next to them: `1.66` is stored as 1.6600000000000001
// (measured on 26.3). JSONExtract reads every one exactly, but a file of it is twice as large and slower to load.
nonisolated internal struct SQLExportClickHouseFloatLiteral {
    private let typeName: String

    internal init?(typeName: String, databaseTypeId: String, serverVersion: String?) {
        guard databaseTypeId == "ClickHouse", !Self.readsFloatsExactly(serverVersion) else { return nil }
        let aggregate = "SimpleAggregateFunction("
        let typeName = typeName.hasPrefix(aggregate)
            ? String(typeName.dropFirst(aggregate.count).dropLast().drop { $0 != " " }.dropFirst()) : typeName
        // A tuple's element is its type, or its name and its type.
        guard !typeName.contains("`") else { return nil }
        let names = typeName.split { "(),".contains($0) }.compactMap { $0.split(separator: " ").last }
        let floats: Set<Substring> = [
            "Float32", "Float64", "Point", "Ring", "LineString", "MultiLineString", "Polygon", "MultiPolygon"
        ]
        let wrappers: Set<Substring> = ["Nullable", "LowCardinality", "Array", "Tuple"]
        guard names.contains(where: floats.contains), names.allSatisfy({ floats.contains($0) || wrappers.contains($0) }) else {
            return nil
        }
        self.typeName = typeName
    }

    private static func readsFloatsExactly(_ version: String?) -> Bool {
        let numbers = (version ?? "").split(separator: ".").prefix(2).compactMap { Int($0) }
        return numbers.count == 2 && (numbers[0], numbers[1]) >= (26, 7)
    }

    // Nil for text that is not floats, and for what every version reads exactly: a whole number, nan and inf.
    internal func render(_ value: String) -> String? {
        if value.utf8.count <= 15, Int(value) != nil || ["nan", "inf", "-inf"].contains(value) { return nil }
        var json = ""
        var rest = value[...]
        while let first = rest.first {
            if let bracket = ["(": "[", ")": "]", "[": "[", "]": "]", ",": ",", " ": ""][first] {
                json += bracket
                rest = rest.dropFirst()
                continue
            }
            let word = rest.prefix { !"()[], ".contains($0) }
            guard let element = Self.element(word) else { return nil }
            json += element
            rest = rest[word.endIndex...]
        }
        return "JSONExtract('\(json)', '\(typeName)')"
    }

    private static func element(_ word: Substring) -> String? {
        switch word {
        case "NULL": return "null"
        case "nan", "inf", "-inf": return "\"\(word)\""
        default:
            guard PluginNumericLiteral.isValid(String(word)) else { return nil }
            // A whole number past UInt64 makes JSONExtract answer an empty array.
            return word.contains { ".eE".contains($0) } ? String(word) : "\(word).0"
        }
    }
}
