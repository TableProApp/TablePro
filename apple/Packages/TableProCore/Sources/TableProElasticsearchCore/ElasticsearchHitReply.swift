import Foundation
import TableProWireIO

// The hits of a search reply, read only as far as a limited read keeps them.
public enum ElasticsearchHitReply {
    // `hitBytes` counts the cells the grid shows for one hit.
    public static func limit(
        rowCap: Int?,
        byteLimit: Int,
        hitBytes: @escaping @Sendable (_ hit: [String: Any]) -> Int
    ) -> JSONReplyLimit {
        JSONReplyLimit(
            rowArrays: [[.member("hits"), .member("hits")]],
            rowCap: rowCap,
            byteLimit: byteLimit
        ) { row in
            ((try? JSONSerialization.jsonObject(with: row)) as? [String: Any]).map(hitBytes) ?? 0
        }
    }

    // Whether the reply to a console request is hits and nothing that follows them. Aggregations and suggestions come
    // after the hits and turn the whole reply into JSON on screen, so a search that may ask for either is not cut.
    public static func isAllOf(method: String, path: String, body: String?) -> Bool {
        guard ["GET", "POST"].contains(method.uppercased()), let parts = URLComponents(string: path),
              parts.percentEncodedPath.split(separator: "/").last == "_search"
        else { return false }
        // `source` carries the body in the URL.
        let asksInURL = (parts.queryItems ?? []).contains { $0.name == "source" || $0.name.hasPrefix("suggest") }
        guard !asksInURL else { return false }
        guard let body, !body.isEmpty else { return true }
        guard let search = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] else {
            return false
        }
        return ["aggs", "aggregations", "suggest"].allSatisfy { search[$0] == nil }
    }
}
