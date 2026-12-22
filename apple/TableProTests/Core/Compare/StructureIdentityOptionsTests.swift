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

    // As PostgreSQL reads it: no `extra`, the kind beside the seed and increment, or no identity at all.
    private func postgresTable(_ identity: PluginIdentityOptions?) -> TableStructureSnapshot {
        let id = PluginColumnInfo(
            name: "id",
            dataType: "integer",
            isNullable: false,
            identityKind: identity?.kind,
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

    private static let always = PluginIdentityOptions(seed: "1", increment: "1", kind: .always)
    private static let byDefault = PluginIdentityOptions(seed: "1", increment: "1", kind: .byDefault)

    @Test("ALWAYS against BY DEFAULT is a change whether the seed is ignored or not", arguments: [true, false])
    func kindIsCompared(ignoresSeed: Bool) throws {
        var options = StructureCompareOptions()
        options.ignoreAutoIncrementSeed = ignoresSeed
        let result = StructureDiffEngine(options: options).compareTable(
            source: postgresTable(Self.always), target: postgresTable(Self.byDefault)
        )
        let change = try #require(modification(result))
        #expect(change.new.toPlugin().identity?.kind == .always)
        #expect(change.old.toPlugin().identity?.kind == .byDefault)
    }

    @Test("A kind only one side reports is no change")
    func oneSidedKindIsIdentical() {
        let result = StructureDiffEngine().compareTable(
            source: table(identity: PluginIdentityOptions(seed: "1", increment: "1")),
            target: table(identity: Self.always)
        )
        #expect(result.status == .identical)
    }

    @Test("Ignoring the seed, a new kind keeps the target's seed")
    func ignoredSeedKeepsTheTargetsUnderANewKind() throws {
        let result = StructureDiffEngine().compareTable(
            source: postgresTable(PluginIdentityOptions(seed: "1000", increment: "1", kind: .always)),
            target: postgresTable(Self.byDefault)
        )
        let change = try #require(modification(result))
        #expect(change.new.toPlugin().identity == Self.always)
    }

    @Test("Ignoring the seed, an identity added to a plain column keeps its kind and increment")
    func ignoredSeedOverAPlainColumnKeepsTheKind() throws {
        let result = StructureDiffEngine().compareTable(
            source: postgresTable(PluginIdentityOptions(seed: "1000", increment: "5", kind: .always)),
            target: postgresTable(nil)
        )
        let change = try #require(modification(result))
        #expect(change.new.toPlugin().autoIncrement)
        #expect(change.new.toPlugin().identity == PluginIdentityOptions(seed: "", increment: "5", kind: .always))
        #expect(!change.old.toPlugin().autoIncrement)
    }

    @Test("Comparing the seed, options one side could not read are no change")
    func unreadOptionsAreIdentical() {
        let result = StructureDiffEngine(options: comparingSeeds()).compareTable(
            source: postgresTable(Self.always),
            target: postgresTable(PluginIdentityOptions(seed: "", increment: "", kind: .always))
        )
        #expect(result.status == .identical)
    }

    @Test("The definition shows the kind, and leaves out options that were not read")
    func definitionShowsTheKind() {
        #expect(TableDefinitionRenderer.lines(for: postgresTable(Self.always))
            .contains("  COLUMN id integer NOT NULL AUTO_INCREMENT(1,1) GENERATED ALWAYS"))
        #expect(TableDefinitionRenderer.lines(for: postgresTable(PluginIdentityOptions(seed: "", increment: "", kind: .byDefault)))
            .contains("  COLUMN id integer NOT NULL AUTO_INCREMENT GENERATED BY DEFAULT"))
    }

    @Test("The two definitions read apart when only the seed or increment differs")
    func definitionShowsThem() {
        let source = TableDefinitionRenderer.lines(for: table(identity: Self.sourceIdentity))
        #expect(source.contains("  COLUMN id int NOT NULL AUTO_INCREMENT(1000,5)"))
        #expect(source != TableDefinitionRenderer.lines(for: table(identity: Self.targetIdentity)))
        #expect(TableDefinitionRenderer.lines(for: table(identity: nil)).contains("  COLUMN id int NOT NULL AUTO_INCREMENT"))
    }
}
