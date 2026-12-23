import Foundation

// `_bulk` answers 200 when some of its operations failed, and says so in the body.
public struct ElasticsearchBulkFailure: Equatable, Sendable {
    private static let reasonLimit = 5

    // Nil when `filter_path` left some operations out of the reply, so neither the total nor a position can be told.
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
        let operations = (reply["items"] as? [[String: Any]] ?? []).map { $0.values.first as? [String: Any] ?? [:] }
        let failed = operations.enumerated().filter { $0.element["error"] != nil }
        guard !failed.isEmpty || reply["errors"] as? Bool == true else { return nil }

        // An unfiltered item always carries its status.
        let isComplete = !failed.isEmpty && operations.allSatisfy { $0["status"] != nil }
        operationCount = isComplete ? operations.count : nil
        positions = isComplete ? Self.ranges(failed.map { $0.offset + 1 }) : ""
        failedCount = failed.count
        reasons = failed.prefix(Self.reasonLimit).map { offset, operation in
            let target = [operation["_index"], operation["_id"]].compactMap { $0 as? String }.joined(separator: "/")
            let text = [target, Self.reason(from: operation["error"])].filter { !$0.isEmpty }.joined(separator: ": ")
            return isComplete ? "\(offset + 1). \(text)" : text
        }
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
