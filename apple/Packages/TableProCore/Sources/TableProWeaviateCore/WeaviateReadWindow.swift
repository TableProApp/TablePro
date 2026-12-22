import Foundation

// The part of PluginKit's read budget a window needs, so this module stays free of PluginKit.
public protocol WeaviateReadBudget: Sendable {
    var isSpent: Bool { get }
    mutating func keep(rowOfBytes size: Int)
    func nextPageSize(maximum: Int) -> Int
}

// A read under a byte limit, a page at a time, up to the object that crosses the limit. It keeps no more objects than
// the read asked for, and one past the cap, which tells a cut result from one that ended at the cap.
public struct WeaviateReadWindow<Item, Budget: WeaviateReadBudget> {
    public private(set) var items: [Item] = []
    public private(set) var isFinished: Bool
    private let wanted: Int
    private let pageCeiling: Int
    private var budget: Budget

    public init(limit: Int, rowCap: Int?, pageCeiling: Int, budget: Budget) {
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        let pastCap = cap.map { $0 == .max ? $0 : $0 + 1 } ?? .max
        wanted = min(max(0, limit), pastCap)
        self.pageCeiling = max(1, pageCeiling)
        self.budget = budget
        isFinished = wanted == 0
    }

    public var reachedByteLimit: Bool { budget.isSpent }

    public var nextPageSize: Int {
        budget.nextPageSize(maximum: min(pageCeiling, max(1, wanted - items.count)))
    }

    // `bytes` measures an object as the grid shows it. `asked` is the limit the request named, so a short page ends the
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
}

// A console `GET /v1/objects` that names its own limit: run again from its own `offset` for more objects, or read a
// page at a time past the last object's id when the request pages with `after`.
public struct WeaviateObjectListPaging: Sendable, Equatable {
    public let offset: Int
    public let limit: Int
    public let continuesAfter: Bool
    private let route: String
    private let keptItems: [URLQueryItem]
    private let after: String?

    // Nil for any other request, and for a list without a limit of its own: the server's default page is a setting the
    // request cannot see.
    public init?(method: String, path: String) {
        guard method.uppercased() == "GET", let components = URLComponents(string: path) else { return nil }
        let route = components.percentEncodedPath
        guard route == "/v1/objects" || route == "/v1/objects/" else { return nil }
        var limit: Int?
        var offset: Int?
        var after: String?
        var kept: [URLQueryItem] = []
        for item in components.queryItems ?? [] {
            switch item.name {
            case "limit":
                guard let value = item.value.flatMap({ Int($0) }) else { return nil }
                limit = value
            case "offset":
                guard let value = item.value.flatMap({ Int($0) }) else { return nil }
                offset = value
            case "after":
                after = item.value ?? ""
            default:
                kept.append(item)
            }
        }
        guard let limit, limit > 0, (offset ?? 0) >= 0 else { return nil }
        // The server refuses `after` beside `offset`, so such a request is left for it to answer.
        if after != nil, offset != nil { return nil }
        self.offset = offset ?? 0
        self.limit = limit
        continuesAfter = after != nil
        self.route = route
        keptItems = kept
        self.after = after
    }

    // `after` is the id of the last object read, for a list that pages by it; nil keeps the request's own.
    public func path(offset: Int, limit: Int, after: String?) -> String {
        var items = keptItems + [URLQueryItem(name: "limit", value: String(limit))]
        if continuesAfter {
            items.append(URLQueryItem(name: "after", value: after ?? self.after ?? ""))
        } else {
            items.append(URLQueryItem(name: "offset", value: String(offset)))
        }
        var components = URLComponents()
        components.percentEncodedPath = route
        components.queryItems = items
        return components.string ?? route
    }
}
