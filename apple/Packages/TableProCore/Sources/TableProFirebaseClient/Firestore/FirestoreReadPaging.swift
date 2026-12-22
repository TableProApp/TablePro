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
