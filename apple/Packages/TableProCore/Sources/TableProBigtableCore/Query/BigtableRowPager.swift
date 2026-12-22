import Foundation

// A ReadRows body read a page at a time: each page asks for the rows past the last key the one before it returned, in
// the body's own order, so the caller can stop between pages.
public struct BigtableRowPager {
    private let client: BigtableClient
    private let table: String
    private let body: [String: Any]
    private let keys: [Data]
    private let ranges: [BigtableKeyBounds]
    private let reversed: Bool
    private var after: Data?
    private var isOver = false

    // Nil when the body's row set holds something other than base64 keys and key ranges.
    public init?(client: BigtableClient, table: String, body: [String: Any]) {
        var keys: [Data] = []
        var ranges: [BigtableKeyBounds] = []
        if let rows = body["rows"] {
            guard let rowSet = rows as? [String: Any] else { return nil }
            for (field, value) in rowSet {
                switch field {
                case "rowKeys":
                    guard let encoded = value as? [String] else { return nil }
                    for text in encoded {
                        guard let key = Self.base64(text) else { return nil }
                        keys.append(key)
                    }
                case "rowRanges":
                    guard let encoded = value as? [[String: Any]] else { return nil }
                    for range in encoded {
                        guard let bounds = Self.bounds(range) else { return nil }
                        ranges.append(bounds)
                    }
                default:
                    return nil
                }
            }
        }
        self.client = client
        self.table = table
        self.body = body
        self.keys = keys
        self.ranges = ranges
        self.reversed = body["reversed"] as? Bool ?? false
    }

    // Nil once the read is over: a page came back short of its limit, or no row is left past the last key.
    public mutating func next(limit: Int) async throws -> [BigtableRow]? {
        guard !isOver else { return nil }
        let limit = max(1, limit)
        guard let body = body(after: after, limit: limit) else {
            isOver = true
            return nil
        }
        let rows = try await client.readRows(table: table, body: body)
        if rows.count < limit {
            isOver = true
        }
        after = rows.last?.key ?? after
        return rows
    }

    func body(after key: Data?, limit: Int) -> [String: Any]? {
        var body = self.body
        body["rowsLimit"] = String(limit)
        guard let key else { return body }
        // No keys and no ranges is the whole table.
        var selection = keys.isEmpty && ranges.isEmpty ? [BigtableKeyBounds()] : ranges
        for index in selection.indices {
            if reversed {
                selection[index].lowerEnd(key, closed: false)
            } else {
                selection[index].raiseStart(key, closed: false)
            }
        }
        let liveRanges = selection.filter { !$0.isEmpty }
        let liveKeys = keys.filter { reversed ? $0.lexicographicallyPrecedes(key) : key.lexicographicallyPrecedes($0) }
        guard !liveRanges.isEmpty || !liveKeys.isEmpty else { return nil }
        var rows: [String: Any] = [:]
        if !liveKeys.isEmpty { rows["rowKeys"] = liveKeys.map { $0.base64EncodedString() } }
        if !liveRanges.isEmpty { rows["rowRanges"] = liveRanges.map(\.rangeJSON) }
        body["rows"] = rows
        return body
    }

    // An empty key leaves its end of the range open, as the server reads it.
    private static func bounds(_ range: [String: Any]) -> BigtableKeyBounds? {
        var bounds = BigtableKeyBounds()
        for (field, value) in range {
            guard let text = value as? String, let key = base64(text) else { return nil }
            guard !key.isEmpty else { continue }
            switch field {
            case "startKeyClosed": bounds.start = BigtableKeyBounds.Bound(key: key, isClosed: true)
            case "startKeyOpen": bounds.start = BigtableKeyBounds.Bound(key: key, isClosed: false)
            case "endKeyClosed": bounds.end = BigtableKeyBounds.Bound(key: key, isClosed: true)
            case "endKeyOpen": bounds.end = BigtableKeyBounds.Bound(key: key, isClosed: false)
            default: return nil
            }
        }
        return bounds
    }

    // The server also reads the URL-safe alphabet and unpadded text.
    static func base64(_ text: String) -> Data? {
        var standard = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        standard += String(repeating: "=", count: (4 - standard.count % 4) % 4)
        return Data(base64Encoded: standard)
    }
}
