import Foundation
import TableProDamengCore
import TableProPluginKit

extension DamengPluginDriver {
    // A DM sequence belongs to no column: an identity is the table's own counter.
    func fetchSequences(schema: String?) async throws -> [PluginSequenceInfo] {
        let owner = effectiveSchema(schema)
        return try await catalogRows(DamengCatalogQueries.sequences(schema: owner))
            .compactMap(DamengCatalogQueries.sequenceRow)
            .map { sequence in
                PluginSequenceInfo(
                    name: sequence.name,
                    ddl: DamengCatalogQueries.sequenceDDL(sequence, quote: quoteIdentifier),
                    schema: sequence.schema ?? owner
                )
            }
    }

    // ALL_SEQUENCES keeps no START WITH, and LAST_NUMBER runs ahead of the next value by the cache.
    func fetchSequenceDetails(sequence: String, schema: String?) async throws -> PluginSequenceDetails? {
        let owner = effectiveSchema(schema)
        let rows = try await catalogRows(DamengCatalogQueries.sequences(schema: owner, name: sequence))
        guard let row = rows.compactMap(DamengCatalogQueries.sequenceRow).first else {
            throw PluginObjectSourceError.notFound(sequence)
        }
        return PluginSequenceDetails(
            name: row.name,
            schema: row.schema ?? owner,
            dataType: nil,
            startValue: nil,
            increment: row.increment.flatMap { Int64($0) },
            minValue: row.minValue.flatMap { Int64($0) },
            maxValue: row.maxValue.flatMap { Int64($0) },
            cacheSize: row.cacheSize.flatMap { Int64($0) },
            cycles: row.cycles,
            lastValue: nil,
            nextValue: nil,
            ownedByTable: nil,
            ownedByColumn: nil
        )
    }
}
