//
//  CompareIndexRules.swift
//  TablePro
//

import Foundation

// What the two servers don't both keep of an index, which is then no difference between them.
internal struct CompareIndexRules: Equatable {
    internal let comparesKeyOrder: Bool
    internal let writesKeyOrder: Bool
    internal let comparesVisibility: Bool

    internal init(source: CompareSyncEngineFamily.IndexStorage, target: CompareSyncEngineFamily.IndexStorage) {
        comparesKeyOrder = CompareSyncEngineFamily.comparesKeyOrder(source.keyOrder, target.keyOrder)
        writesKeyOrder = source.keyOrder != .ignored && target.keyOrder != .ignored
        comparesVisibility = source.hidesIndexes && target.hidesIndexes
    }

    internal static let everything: CompareIndexRules = {
        let storage = CompareSyncEngineFamily.IndexStorage(keyOrder: .stored, hidesIndexes: true)
        return CompareIndexRules(source: storage, target: storage)
    }()

    // As the script writes it.
    internal func written(_ snapshot: TableStructureSnapshot) -> TableStructureSnapshot {
        writesKeyOrder ? snapshot : snapshot.droppingKeyOrder()
    }

    internal func compared(_ snapshot: TableStructureSnapshot) -> TableStructureSnapshot {
        let ordered = comparesKeyOrder ? snapshot : snapshot.droppingKeyOrder()
        return comparesVisibility ? ordered : ordered.droppingIndexVisibility()
    }

    // `compared` took something out of the indexes the changes carry, and the script writes them whole.
    internal func restoringIndexes(
        in result: TableDiffResult,
        from snapshots: [TableStructureSnapshot?]
    ) -> TableDiffResult {
        guard !comparesKeyOrder || !comparesVisibility else { return result }
        let whole = Dictionary(
            snapshots.compactMap { $0?.indexes }.joined().map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first }
        )
        return TableDiffResult(
            tableName: result.tableName,
            schema: result.schema,
            status: result.status,
            changes: result.changes.map { change in
                switch change {
                case .addIndex(let index): .addIndex(whole[index.id]?.besideItsTable() ?? index)
                case .deleteIndex(let index): .deleteIndex(whole[index.id] ?? index)
                default: change
                }
            },
            notes: result.notes,
            comparisonError: result.comparisonError
        )
    }

    internal func notice(for snapshots: [TableStructureSnapshot]) -> CompareNotice? {
        CompareNotice.joined(
            !comparesKeyOrder && snapshots.contains(where: \.hasDescendingKeys) ? keyOrderNotice : nil,
            !comparesVisibility && snapshots.contains(where: \.hasHiddenIndexes) ? Self.visibilityNotice : nil
        )
    }

    private var keyOrderNotice: CompareNotice {
        let detail = writesKeyOrder
            ? String(localized: """
                One of the two servers isn't known to store DESC in an index. Indexes that differ only in that count as \
                equal, and the script writes DESC where the source has it.
                """)
            : String(localized: """
                One of the two servers doesn't store DESC in an index. Indexes that differ only in that count as equal, \
                and the script writes them ascending.
                """)
        return CompareNotice(title: String(localized: "Index Order Not Compared"), detail: detail)
    }

    private static var visibilityNotice: CompareNotice {
        CompareNotice(
            title: String(localized: "Index Visibility Not Compared"),
            detail: String(localized: """
                One of the two servers can't hide an index from its optimizer, or isn't known to. Indexes that differ \
                only in that count as equal.
                """)
        )
    }
}
