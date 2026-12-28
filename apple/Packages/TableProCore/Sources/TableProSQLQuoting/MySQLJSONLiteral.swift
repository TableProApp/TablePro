import Foundation

// MySQL compares a JSON column by value and a string literal as a JSON string, so `doc = '{"a": 1}'` finds nothing.
// Only a value that is JSON is cast: the server refuses the cast for anything else, and `doc = 'abc'` does find "abc".
nonisolated public enum MySQLJSONLiteral {
    public static func isJSON(_ value: String) -> Bool {
        (try? JSONSerialization.jsonObject(with: Data(value.utf8), options: .fragmentsAllowed)) != nil
    }

    public static func cast(_ quotedLiteral: String) -> String {
        "CAST(\(quotedLiteral) AS JSON)"
    }

    // A comma inside an object, an array or a string is part of the value. Items come trimmed, empty ones left out.
    public static func listItems(_ list: String) -> [String] {
        let parts = list.split(separator: ",", omittingEmptySubsequences: false)
        var items: [String] = []
        var start = parts.startIndex
        while start < parts.endIndex {
            var end = parts.index(after: start)
            var item = trimmed(parts[start])
            if let opening = item.first, "{[\"".contains(opening), !isJSON(item) {
                var joined = String(parts[start])
                for next in end ..< parts.endIndex {
                    joined += "," + parts[next]
                    guard isJSON(joined) else { continue }
                    item = trimmed(joined)
                    end = parts.index(after: next)
                    break
                }
            }
            if !item.isEmpty { items.append(item) }
            start = end
        }
        return items
    }

    private static func trimmed(_ text: some StringProtocol) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
