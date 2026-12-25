import Foundation
import TableProFirebaseCore

public extension RealtimeDatabaseReadPlan {
    // A page of a read in key order, past `lastKey` in the read's direction. The API has no offset, so only the first
    // page skips `skipping` children, which it fetches and drops.
    static func keyPage(ascending: Bool, after lastKey: String?, skipping: Int, count: Int) -> RealtimeDatabaseReadPlan {
        let count = max(1, count)
        guard let lastKey else {
            let skipped = max(0, skipping)
            return RealtimeDatabaseReadPlan(
                order: .key, ascending: ascending, bounds: [:], fetchCount: skipped + count, dropCount: skipped
            )
        }
        let bound = ascending ? "startAfter" : "endBefore"
        return RealtimeDatabaseReadPlan(
            order: .key,
            ascending: ascending,
            bounds: [bound: FirebaseJSON.string(lastKey).text()],
            fetchCount: count,
            dropCount: 0
        )
    }
}

public extension RealtimeDatabaseRowSet {
    // The UTF-8 length of the cells the child shows as a row under `nodePath`, as a read budget counts them.
    static func cellBytes(of child: (key: String, value: FirebaseJSON), nodePath: String) -> Int {
        let row = RealtimeDatabaseRowSet(children: [child], nodePath: nodePath).rows.first ?? []
        return row.reduce(0) { total, cell in total + (cell?.utf8.count ?? 0) }
    }
}
