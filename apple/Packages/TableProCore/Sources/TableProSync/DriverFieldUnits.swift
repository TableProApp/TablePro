import Foundation

// A connection's driver fields, merged by unit when a push lands on a newer server copy (core ADR 0146, Merging): the
// DuckDB file, the file access with the path it was given for, and the other fields. A unit this device left as its
// base had it takes the server's, so a file moved or access turned off on another device stands beside an edit here.
public enum DriverFieldUnits {
    private static let units: [Set<String>] = [["duckdbFilePath"], ["duckdbAllowFileAccess", "duckdbFileAccessPath"]]

    // Nil when any side does not read as driver fields: the push then keeps this device's whole, as before units.
    public static func merged(base: Data?, local: Data?, server: Data?) -> [String: String]? {
        guard let base = decode(base), let local = decode(local), let server = decode(server) else { return nil }
        var merged: [String: String] = [:]
        for unit in 0...units.count {
            let mine = slice(local, unit)
            let taken = isSame(mine, slice(base, unit)) ? slice(server, unit) : mine
            merged.merge(taken) { _, new in new }
        }
        return merged
    }

    // Byte for byte: two spellings of é in a path can name two files.
    private static func isSame(_ lhs: [String: String], _ rhs: [String: String]) -> Bool {
        lhs.count == rhs.count && lhs.allSatisfy { key, value in rhs[key].map { $0.utf8.elementsEqual(value.utf8) } ?? false }
    }

    private static func slice(_ fields: [String: String], _ unit: Int) -> [String: String] {
        fields.filter { key, _ in unitIndex(of: key) == unit }
    }

    private static func unitIndex(of key: String) -> Int {
        units.firstIndex { $0.contains(key) } ?? units.count
    }

    // An absent field is no driver fields.
    private static func decode(_ data: Data?) -> [String: String]? {
        guard let data else { return [:] }
        return try? JSONDecoder().decode([String: String].self, from: data)
    }
}
