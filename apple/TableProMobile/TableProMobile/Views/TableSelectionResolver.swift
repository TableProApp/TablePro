import Foundation
import TableProModels

nonisolated enum TableSelectionResolver {
    static func resolve(pendingName: String?, in tables: [TableInfo]) -> TableInfo? {
        guard let pendingName else { return nil }
        // By bytes: Redis and most servers keep apart two spellings of a name String equates.
        return tables.first { CatalogName.same($0.name, pendingName) }
    }

    static func keeping(_ selection: TableInfo?, in tables: [TableInfo]) -> TableInfo? {
        guard let selection else { return nil }
        return tables.contains(selection) ? selection : nil
    }
}
