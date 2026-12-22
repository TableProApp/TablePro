import Foundation

// The part of PluginKit's read budget a window needs, so this module stays free of PluginKit.
public protocol QdrantReadBudget: Sendable {
    var isSpent: Bool { get }
    mutating func keep(rowOfBytes size: Int)
    func nextPageSize(maximum: Int) -> Int
}

// A read under a byte limit, a page at a time, up to the point that crosses the limit. It keeps no more points than the
// read asked for, and one past the cap, which tells a cut result from one that ended at the cap.
public struct QdrantReadWindow<Item, Budget: QdrantReadBudget> {
    public private(set) var items: [Item] = []
    public private(set) var isFinished: Bool
    private let wanted: Int
    private let pageCeiling: Int
    private var budget: Budget

    // `limit` is the read's own, nil when it names none.
    public init(limit: Int?, rowCap: Int?, pageCeiling: Int, budget: Budget) {
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        let pastCap = cap.map { $0 == .max ? $0 : $0 + 1 } ?? .max
        wanted = min(max(0, limit ?? .max), pastCap)
        self.pageCeiling = max(1, pageCeiling)
        self.budget = budget
        isFinished = wanted == 0
    }

    public var reachedByteLimit: Bool { budget.isSpent }

    public var nextPageSize: Int {
        budget.nextPageSize(maximum: min(pageCeiling, max(1, wanted - items.count)))
    }

    // `bytes` measures a point as the grid shows it. `asked` is the limit the request named, so a short page ends the
    // read.
    public mutating func absorb(_ page: [Item], asked: Int, bytes: (Item) -> Int) {
        guard !isFinished else { return }
        for item in page {
            guard items.count < wanted, !budget.isSpent else { break }
            items.append(item)
            budget.keep(rowOfBytes: bytes(item))
        }
        isFinished = budget.isSpent || items.count >= wanted || page.count < asked
    }

    // For a page that names no next one.
    public mutating func finish() {
        isFinished = true
    }

    // Pages of `read(offset, limit)` from `start`, for a server that applies an offset to each request.
    public mutating func fill(
        from start: Int,
        read: (_ offset: Int, _ limit: Int) async throws -> [Item],
        bytes: (Item) -> Int
    ) async throws {
        while !isFinished {
            try Task.checkCancellation()
            let asked = nextPageSize
            let page = try await read(start + items.count, asked)
            absorb(page, asked: asked, bytes: bytes)
        }
    }
}

// A console `scroll` read a page at a time: its own limit, and the body for any page of it. Each answer names the id
// the next page starts at.
public struct QdrantScrollPaging {
    public static let defaultLimit = 10

    public let limit: Int
    private let body: [String: Any]

    // Nil for any other request, and for a scroll ordered by a payload field, whose pages name no next id.
    public init?(_ request: QdrantConsoleRequest) {
        guard request.method.uppercased() == "POST",
              let route = QdrantPathEncoding.segments(of: request.path),
              route.count == 4, route[0] == "collections", route[2] == "points", route[3] == "scroll"
        else { return nil }
        var object: [String: Any] = [:]
        if let text = request.body {
            guard let parsed = QdrantJSON.parse(text) as? [String: Any] else { return nil }
            object = parsed
        }
        guard object["order_by"] == nil else { return nil }
        let limit: Int
        if let value = object["limit"] {
            guard let number = value as? NSNumber, !QdrantJSON.isBoolean(number),
                  let exact = Int(exactly: number.doubleValue)
            else { return nil }
            limit = exact
        } else {
            limit = Self.defaultLimit
        }
        guard limit > 0 else { return nil }
        self.limit = limit
        body = object
    }

    // `cursor` is the id the last answer named next; nil keeps the scroll's own `offset`.
    public func body(limit: Int, cursor: Any?) throws -> String {
        var page = body
        page["limit"] = limit
        if let cursor {
            page["offset"] = cursor
        }
        return try QdrantJSON.text(page)
    }

    // Nil once the scroll is exhausted.
    public static func nextCursor(in json: Any?) -> Any? {
        let next = ((json as? [String: Any])?["result"] as? [String: Any])?["next_page_offset"]
        return next is NSNull ? nil : next
    }
}
