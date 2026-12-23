import Foundation

// `_bulk` answers 200 when some of its operations failed, with `errors: true` and the reason in each item.
public struct ElasticsearchBulkFailure: Equatable, Sendable {
    private static let reasonLimit = 5

    public let failedCount: Int
    public let operationCount: Int
    // The first few failures, each as "index/id: type: reason".
    public let reasons: [String]

    // Nil when every operation worked, or when the reply is not one to a bulk request.
    public init?(reply: Any?) {
        guard let reply = reply as? [String: Any],
              reply["errors"] as? Bool == true,
              let items = reply["items"] as? [[String: Any]]
        else { return nil }
        let failures = items.compactMap { item -> String? in
            guard let operation = item.values.first as? [String: Any], let error = operation["error"] else { return nil }
            let target = [operation["_index"], operation["_id"]].compactMap { $0 as? String }.joined(separator: "/")
            return target + ": " + Self.reason(from: error)
        }
        guard !failures.isEmpty else { return nil }
        failedCount = failures.count
        operationCount = items.count
        reasons = Array(failures.prefix(Self.reasonLimit))
    }

    private static func reason(from error: Any) -> String {
        guard let error = error as? [String: Any] else { return String(describing: error) }
        let cause = error["caused_by"] as? [String: Any]
        return [error["type"], error["reason"], cause?["reason"]]
            .compactMap { $0 as? String }
            .joined(separator: ": ")
    }
}
