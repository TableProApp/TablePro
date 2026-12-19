import Foundation
import TableProDamengCore
import TableProPluginKit

extension DamengPluginDriver {
    // A partition is a segment of one table with no name to open, drop or rename, so it carries no relation type.
    // Two statements, the second only for a composite table. A partition whose subpartitions cannot be told apart from
    // another schema's table shows with none.
    func fetchPartitionDetails(table: String, schema: String?) async throws -> [PluginPartitionInfo] {
        let owner = effectiveSchema(schema)
        let partitions = try await catalogRows(DamengCatalogQueries.partitions(schema: owner, table: table))
            .compactMap(DamengCatalogQueries.partitionRow)
        guard !partitions.isEmpty else { return [] }

        var subpartitions: [String: [DamengSubpartitionRow]] = [:]
        if partitions.contains(where: \.isComposite) {
            let query = DamengCatalogQueries.subpartitions(schema: owner, table: table)
            for row in try await catalogRows(query).compactMap(DamengCatalogQueries.subpartitionRow) {
                subpartitions[row.parent, default: []].append(row)
            }
        }

        return partitions.flatMap { partition -> [PluginPartitionInfo] in
            let children = subpartitions[partition.name] ?? []
            let parent = PluginPartitionInfo(
                name: partition.name,
                bound: partition.bound,
                ordinalPosition: partition.position,
                rowCount: partition.rowCount,
                relationType: nil,
                isSubpartitioned: !children.isEmpty
            )
            return [parent] + children.map { child in
                PluginPartitionInfo(
                    name: child.name,
                    ordinalPosition: child.position,
                    relationType: nil,
                    parentPartitionName: partition.name
                )
            }
        }
    }
}
