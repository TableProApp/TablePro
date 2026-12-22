import Foundation

// A console `_search` whose leading hits can be asked for alone: the window it asked for, and the request for them.
public struct ElasticsearchSearchPaging {
    public static let defaultSize = 10

    // Keys whose answer is not a list of hits, or whose hits change with the page size: a rescore, kNN or rank window
    // defaults to `size`.
    static let wholeReadKeys: Set<String> = [
        "aggs", "aggregations", "suggest", "rescore", "knn", "rank", "retriever", "sub_searches"
    ]

    public let from: Int
    public let size: Int
    private let path: String
    private let body: [String: Any]

    // Nil for anything else, which the server answers in one reply: another endpoint, a scroll, a search whose `from`
    // or `size` is not a number, one of `wholeReadKeys`, or a `source` query parameter.
    public init?(method: String, path: String, body: String?) {
        let verb = method.uppercased()
        guard verb == "GET" || verb == "POST" else { return nil }
        let parts = path.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
        let route = parts.first.map(String.init) ?? ""
        guard route.split(separator: "/").last == "_search" else { return nil }

        var object: [String: Any] = [:]
        if let body, !body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            guard let parsed = try? JSONSerialization.jsonObject(with: Data(body.utf8)) as? [String: Any] else {
                return nil
            }
            object = parsed
        }
        guard Self.wholeReadKeys.isDisjoint(with: object.keys) else { return nil }
        guard var from = Self.integer(object["from"], absent: 0),
              var size = Self.integer(object["size"], absent: Self.defaultSize)
        else { return nil }

        // A query string `from` or `size` wins over the body's, so it moves into the body.
        var kept: [Substring] = []
        if parts.count == 2 {
            for item in parts[1].split(separator: "&", omittingEmptySubsequences: true) {
                let name = item.split(separator: "=", maxSplits: 1).first.map(String.init) ?? ""
                let value = item.split(separator: "=", maxSplits: 1).dropFirst().first.map(String.init) ?? ""
                switch name {
                // The server prefers a body to `source`, so the body each run sends would drop the query.
                case "scroll", "source":
                    return nil
                case "from":
                    guard let number = Int(value) else { return nil }
                    from = number
                case "size":
                    guard let number = Int(value) else { return nil }
                    size = number
                default:
                    kept.append(item)
                }
            }
        }
        guard from >= 0, size > 0 else { return nil }
        let searchAfter = object["search_after"] != nil
        // The server refuses `from` beside `search_after`, so such a search is left for it to answer.
        if searchAfter, from > 0 { return nil }

        self.from = from
        self.size = size
        self.path = kept.isEmpty ? route : route + "?" + kept.joined(separator: "&")
        self.body = object
    }

    // The search's leading `size` hits, from its own `from`, `search_after` and point in time.
    public func request(size: Int) -> (path: String, body: String)? {
        var page = body
        page["size"] = size
        // A query string `from` left the path, and the server refuses one beside `search_after`.
        if page["search_after"] == nil { page["from"] = from }
        guard JSONSerialization.isValidJSONObject(page),
              let data = try? JSONSerialization.data(withJSONObject: page),
              let text = String(data: data, encoding: .utf8)
        else { return nil }
        return (path, text)
    }

    private static func integer(_ value: Any?, absent: Int) -> Int? {
        guard let value else { return absent }
        if let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() {
            return Int(exactly: number.doubleValue)
        }
        if let text = value as? String { return Int(text) }
        return nil
    }
}
