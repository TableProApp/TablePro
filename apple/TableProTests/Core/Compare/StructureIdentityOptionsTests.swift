//
//  StructureIdentityOptionsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct StructureIdentityOptionsTests {
    private static let sourceIdentity = PluginIdentityOptions(seed: "1000", increment: "5")
    private static let targetIdentity = PluginIdentityOptions(seed: "1", increment: "1")
    private static let seedOnly = PluginIdentityOptions(seed: "1000", increment: "1")

    private func table(_ dataType: String = "int", identity: PluginIdentityOptions?) -> TableStructureSnapshot {
        let id = PluginColumnInfo(
            name: "id",
            dataType: dataType,
            isNullable: false,
            extra: "IDENTITY",
            identityKind: .always,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            classificationTypeName: nil,
            columnCheck: nil,
            identity: identity
        )
        return TableStructureSnapshot.from(
            table: PluginTableInfo(name: "orders"), columns: [id], indexes: [], foreignKeys: []
        )
    }

    private func comparingSeeds() -> StructureCompareOptions {
        var options = StructureCompareOptions()
        options.ignoreAutoIncrementSeed = false
        return options
    }

    private func modification(_ result: TableDiffResult) -> (old: EditableColumnDefinition, new: EditableColumnDefinition)? {
        for case .modifyColumn(let old, let new) in result.changes { return (old, new) }
        return nil
    }

    @Test("A table created from a comparison keeps the source's seed and increment")
    func createKeepsTheSources() {
        let created = table(identity: Self.sourceIdentity).droppingCatalogSpellings(ownSchema: "dbo")
        #expect(created.columns.first?.toPlugin().identity == Self.sourceIdentity)
    }

    @Test("Ignoring the seed, a difference in it alone is no change")
    func ignoredSeedAloneIsIdentical() {
        let result = StructureDiffEngine().compareTable(
            source: table(identity: Self.seedOnly), target: table(identity: Self.targetIdentity)
        )
        #expect(result.status == .identical)
    }

    @Test("Ignoring the seed, a new increment is a change that keeps the target's seed", arguments: [
        PluginIdentityOptions(seed: "1", increment: "5"),
        Self.sourceIdentity,
    ])
    func ignoredSeedStillComparesTheIncrement(identity: PluginIdentityOptions) throws {
        let result = StructureDiffEngine().compareTable(
            source: table(identity: identity), target: table(identity: Self.targetIdentity)
        )
        let change = try #require(modification(result))
        #expect(change.new.toPlugin().identity == PluginIdentityOptions(seed: "1", increment: "5"))
        #expect(change.old.toPlugin().identity == Self.targetIdentity)
    }

    @Test("An increment only one side reports is no change")
    func oneSidedIncrementIsIdentical() {
        let result = StructureDiffEngine().compareTable(
            source: table(identity: nil), target: table(identity: Self.sourceIdentity)
        )
        #expect(result.status == .identical)
    }

    @Test("Ignoring the seed, a column retyped for another reason keeps the target's")
    func ignoredSeedKeepsTheTargets() throws {
        let result = StructureDiffEngine().compareTable(
            source: table("bigint", identity: Self.seedOnly), target: table(identity: Self.targetIdentity)
        )
        let change = try #require(modification(result))
        #expect(change.new.dataType == "bigint")
        #expect(change.new.toPlugin().identity == Self.targetIdentity)
        #expect(change.old.toPlugin().identity == Self.targetIdentity)
    }

    @Test("Comparing the seed, a new seed or a new increment is a change that carries the source's", arguments: [
        PluginIdentityOptions(seed: "1000", increment: "1"),
        PluginIdentityOptions(seed: "1", increment: "5"),
    ])
    func comparedSeedIsReported(identity: PluginIdentityOptions) throws {
        let result = StructureDiffEngine(options: comparingSeeds()).compareTable(
            source: table(identity: identity), target: table(identity: Self.targetIdentity)
        )
        let change = try #require(modification(result))
        #expect(change.new.toPlugin().identity == identity)
        #expect(change.old.toPlugin().identity == Self.targetIdentity)
    }

    @Test("Comparing the seed, two equal ones are no change")
    func comparedEqualSeedsAreIdentical() {
        let result = StructureDiffEngine(options: comparingSeeds()).compareTable(
            source: table(identity: Self.sourceIdentity), target: table(identity: Self.sourceIdentity)
        )
        #expect(result.status == .identical)
    }

    @Test("The two definitions read apart when only the seed or increment differs")
    func definitionShowsThem() {
        let source = TableDefinitionRenderer.lines(for: table(identity: Self.sourceIdentity))
        #expect(source.contains("  COLUMN id int NOT NULL AUTO_INCREMENT(1000,5)"))
        #expect(source != TableDefinitionRenderer.lines(for: table(identity: Self.targetIdentity)))
        #expect(TableDefinitionRenderer.lines(for: table(identity: nil)).contains("  COLUMN id int NOT NULL AUTO_INCREMENT"))
    }
}
