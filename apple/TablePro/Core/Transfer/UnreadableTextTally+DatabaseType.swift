import Foundation
import TableProPluginKit

extension UnreadableTextTally {
    convenience init(databaseType: DatabaseType) {
        guard RowMatchPolicy.readsUnreadableTextAsReplacement(databaseType) else {
            self.init(holdsUnreadableText: nil)
            return
        }
        self.init(holdsUnreadableText: { RowMatchPolicy.holdsUnreadableText($0, databaseType: databaseType) })
    }

    // A value masked away is not written with U+FFFD, so the count follows the masks the export applies after it.
    static func masked(by policy: MaskingPolicy, table: String?) -> RewriteForHeader? {
        guard !policy.isEmpty else { return nil }
        return { header in
            let masks = policy.columnMasks(table: table, columns: header.columns, typeNames: header.columnTypeNames)
            guard !masks.isEmpty else { return nil }
            return { column, value in masks.value(value, column: column) }
        }
    }
}
