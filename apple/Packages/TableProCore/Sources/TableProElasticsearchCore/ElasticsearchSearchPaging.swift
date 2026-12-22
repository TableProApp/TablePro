import Foundation

// A console `_search` that can be read a page at a time: the window it asked for, and the request for any page of it.
public struct ElasticsearchSearchPaging {
    public static let defaultSize = 10

    // Keys whose answer is not a list of hits, or whose hits change with the page size: a rescore, kNN or rank window
    // defaults to `size`.
    static let wholeReadKeys: Set<String> = [
        "aggs", "aggregations", "suggest", "rescore", "knn", "rank", "retriever", "sub_searches"
    ]

    public let from: Int
    public let size: Int
    public let continuesBySearchAfter: Bool
    private let path: String
    private let body: [String: Any]

    // Nil for anything else, which the server answers in one reply: another endpoint, a scroll, a search whose `from`
    // or `size` is not a number, one of `wholeReadKeys`, a `source` query parameter, or a `search_after` with no
    // point in time.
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
                // The server prefers a body to `source`, so the body each page sends would drop the query.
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
        // Only a point in time adds the `_shard_doc` tiebreaker; without it hits that tie on the last sort values
        // would be skipped between pages.
        if searchAfter, !(object["pit"] is [String: Any]) { return nil }

        self.from = from
        self.size = size
        continuesBySearchAfter = searchAfter
        self.path = kept.isEmpty ? route : route + "?" + kept.joined(separator: "&")
        self.body = object
    }

    // `searchAfter` is the last hit's sort values, for a search that pages that way; nil keeps the search's own.
    // `pointInTime` is the newest id the server answered with.
    public func request(
        from: Int,
        size: Int,
        searchAfter: [Any]?,
        pointInTime: String?
    ) -> (path: String, body: String)? {
        var page = body
        page["size"] = size
        if continuesBySearchAfter {
            if let searchAfter { page["search_after"] = searchAfter }
        } else {
            page["from"] = from
        }
        if let pointInTime, var pit = page["pit"] as? [String: Any] {
            pit["id"] = pointInTime
            page["pit"] = pit
        }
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
