import Foundation
import TableProFirebaseCore

public extension FirestoreQueryBuilder {
    // The same query from the document after `documentPath`, for a query ordered by `__name__` alone.
    static func startingAfter(_ body: FirebaseJSON, documentPath: String, documentRoot: String) -> FirebaseJSON {
        guard case .object(var outer) = body, case .object(var query)? = outer["structuredQuery"] else { return body }
        query["startAt"] = .object([
            "values": .array([.object([
                "referenceValue": .string(FirestorePath.absolute(documentPath, documentRoot: documentRoot))
            ])]),
            "before": .bool(false)
        ])
        outer["structuredQuery"] = .object(query)
        return .object(outer)
    }
}

public extension FirestoreDocument {
    // The bytes of the cells the document shows as a row of `target`, as a read budget counts them.
    func cellBytes(in target: FirestoreCollectionTarget) -> Int {
        let row = FirestoreRowSet(documents: [self], target: target).rows.first ?? []
        return row.reduce(0) { total, cell in
            switch cell {
            case .null: return total
            case .text(let text): return total + text.utf8.count
            case .bytes(let data): return total + data.count
            }
        }
    }
}

// A console `QUERY` read a page at a time: the window its `structuredQuery` asked for, and the body for any page of it.
public struct FirestoreQueryPaging: Sendable {
    public let offset: Int
    public let limit: Int?
    private let outer: [String: FirebaseJSON]
    private let query: [String: FirebaseJSON]

    // Nil for a body the server answers in one reply: a vector search, a transaction it begins, an explained query,
    // or a window that is not a whole number.
    public init?(body: FirebaseJSON) {
        guard case .object(let outer) = body, case .object(let query)? = outer["structuredQuery"],
              query["findNearest"] == nil, outer["newTransaction"] == nil, outer["explainOptions"] == nil
        else { return nil }
        var offset = 0
        if let value = query["offset"] {
            guard let number = Self.wholeNumber(value), number >= 0 else { return nil }
            offset = number
        }
        var limit: Int?
        if let value = query["limit"] {
            guard let number = Self.wholeNumber(value), number > 0 else { return nil }
            limit = number
        }
        self.offset = offset
        self.limit = limit
        self.outer = outer
        self.query = query
    }

    public func body(offset: Int, limit: Int) -> FirebaseJSON {
        var page = query
        page["offset"] = offset > 0 ? FirebaseJSON.int(Int64(offset)) : nil
        page["limit"] = .int(Int64(limit))
        var body = outer
        body["structuredQuery"] = .object(page)
        return .object(body)
    }

    private static func wholeNumber(_ value: FirebaseJSON) -> Int? {
        switch value {
        case .int(let number): return Int(exactly: number)
        case .double(let number): return Int(exactly: number)
        case .string(let text): return Int(text)
        default: return nil
        }
    }
}
