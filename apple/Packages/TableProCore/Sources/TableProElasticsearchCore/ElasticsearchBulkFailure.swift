import Foundation

// `_bulk` answers 200 when some of its operations failed, and says so in the body.
public struct ElasticsearchBulkFailure: Equatable, Sendable {
    private static let reasonLimit = 5

    // Nil when the request has a `filter_path`, which can leave operations out, so neither the total nor a position is
    // sure.
    public let operationCount: Int?
    // Every failed operation, counted from 1, as ranges: "2, 5-9". Empty when the positions can't be told.
    public let positions: String
    public let failedCount: Int
    // The first few failures, each as "2. index/id: type: reason".
    public let reasons: [String]

    public static func isBulk(path: String) -> Bool {
        let endpoint = path.prefix { $0 != "?" && $0 != "#" }
        return endpoint.split(separator: "/").last == "_bulk"
    }

    // Nil when the request is not a bulk one, or when nothing in the reply says that an operation failed.
    public init?(path: String, reply: Any?) {
        guard Self.isBulk(path: path), let reply = reply as? [String: Any] else { return nil }
        let items = reply["items"] as? [[String: Any]] ?? []
        let failed = items.enumerated().compactMap { offset, item -> (offset: Int, operation: [String: Any])? in
            guard let (action, value) = item.first, let operation = value as? [String: Any],
                  Self.failed(action: action, operation: operation)
            else { return nil }
            return (offset, operation)
        }
        guard !failed.isEmpty || reply["errors"] as? Bool == true else { return nil }

        let isComplete = !failed.isEmpty && !path.contains("filter_path")
        operationCount = isComplete ? items.count : nil
        positions = isComplete ? Self.ranges(failed.map { $0.offset + 1 }) : ""
        failedCount = failed.count
        reasons = failed.prefix(Self.reasonLimit).compactMap { offset, operation in
            let target = [operation["_index"], operation["_id"]].compactMap { $0 as? String }.joined(separator: "/")
            let text = [target, Self.reason(from: operation["error"])].filter { !$0.isEmpty }.joined(separator: ": ")
            return isComplete ? "\(offset + 1). \(text)" : text.isEmpty ? nil : text
        }
    }

    // A filter can drop the error and leave the status. Deleting a document that isn't there answers 404 without failing.
    private static func failed(action: String, operation: [String: Any]) -> Bool {
        if operation["error"] != nil { return true }
        guard let status = operation["status"] as? Int, status >= 400 else { return false }
        return !(action == "delete" && status == 404)
    }

    private static func reason(from error: Any?) -> String {
        guard let error = error as? [String: Any] else { return error as? String ?? "" }
        let cause = error["caused_by"] as? [String: Any]
        return [error["type"], error["reason"], cause?["reason"]]
            .compactMap { $0 as? String }
            .joined(separator: ": ")
    }

    private static func ranges(_ positions: [Int]) -> String {
        var ranges: [ClosedRange<Int>] = []
        for position in positions {
            if let last = ranges.last, last.upperBound + 1 == position {
                ranges[ranges.count - 1] = last.lowerBound...position
            } else {
                ranges.append(position...position)
            }
        }
        return ranges
            .map { $0.count == 1 ? "\($0.lowerBound)" : "\($0.lowerBound)-\($0.upperBound)" }
            .joined(separator: ", ")
    }
}
