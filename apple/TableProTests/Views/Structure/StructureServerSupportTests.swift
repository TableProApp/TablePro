//
//  StructureServerSupportTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class StructureSupportStubDriver: PluginDriverStub, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    var hiddenFields: Set<StructureColumnField> = []
    var hiddenIndexTypes: Set<String> = []
    var checkRefusal: String?
    var reorderRefusal: String?

    var unsupportedStructureColumnFields: Set<StructureColumnField> { hiddenFields }
    var unsupportedIndexTypes: Set<String> { hiddenIndexTypes }
    var checkConstraintRefusal: String? { checkRefusal }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        guard case .reorderColumns = operation else { return nil }
        return reorderRefusal
    }

    func ping() async throws {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }
}

private final class DefaultStructureStubDriver: PluginDriverStub, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    func ping() async throws {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }
}

private final class StoragePartsStubDriver: PluginDriverStub, PluginStorageParts, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    func ping() async throws {}
    func fetchStorageParts(table: String, database: String) async throws -> [PluginStoragePart] { [] }
    func mergePartsStatement(table: String, database: String) -> String? { nil }
    func dropPartitionStatement(table: String, database: String, partitionId: String) -> String? { nil }
    func detachPartitionStatement(table: String, database: String, partitionId: String) -> String? { nil }
}

@MainActor
struct StructureServerSupportTests {
    private static let additionalFields: Set<StructureColumnField> = [
        .primaryKey, .generated, .generationExpression
    ]

    private static let legacyServer = StructureServerSupport(
        unsupportedColumnFields: [.generated, .generationExpression],
        unsupportedIndexTypes: ["brin"]
    )

    private func makeManager() -> StructureChangeManager {
        let manager = StructureChangeManager()
        manager.workingColumns = [EditableColumnDefinition.placeholder()]
        return manager
    }

    private func provider(tab: StructureSection, support: StructureServerSupport) -> StructureRowProvider {
        StructureRowProvider(
            changeManager: makeManager(),
            tab: tab,
            databaseType: .postgresql,
            additionalFields: Self.additionalFields,
            serverSupport: support
        )
    }

    @Test("An unrestricted server offers every field and index type")
    func unrestrictedOffersEverything() {
        let support = StructureServerSupport.unrestricted
        #expect(StructureColumnField.allCases.allSatisfy { support.offers($0) })
        #expect(support.offeredIndexTypes(from: EditableIndexDefinition.IndexType.knownTypes)
            == EditableIndexDefinition.IndexType.knownTypes)
    }

    @Test("Index types are matched case-insensitively")
    func indexTypesMatchCaseInsensitively() {
        let offered = Self.legacyServer.offeredIndexTypes(from: EditableIndexDefinition.IndexType.knownTypes)
        #expect(!offered.contains(.brin))
        #expect(offered.contains(.gin))
        #expect(offered.count == EditableIndexDefinition.IndexType.knownTypes.count - 1)
    }

    @Test("A server without generated columns never shows the Generated and Expression columns")
    func legacyServerHidesGeneratedFields() {
        let fields = provider(tab: .columns, support: Self.legacyServer).orderedColumnFields
        #expect(!fields.contains(.generated))
        #expect(!fields.contains(.generationExpression))
        #expect(fields.contains(.primaryKey))
    }

    @Test("A server with generated columns keeps them")
    func modernServerKeepsGeneratedFields() {
        let fields = provider(tab: .columns, support: .unrestricted).orderedColumnFields
        #expect(fields.contains(.generated))
        #expect(fields.contains(.generationExpression))
    }

    @Test("The static field order applies the same server support as the provider")
    func staticOrderMatchesProvider() {
        let fields = StructureRowProvider.orderedFields(
            for: .postgresql,
            additionalFields: Self.additionalFields,
            serverSupport: Self.legacyServer
        )
        #expect(fields == provider(tab: .columns, support: Self.legacyServer).orderedColumnFields)
        #expect(!fields.contains(.generated))
    }

    /// The list is built per row, because it names the row's own type, so it is asked of the row
    /// rather than read from the fixed per-column lists.
    @Test("The index type dropdown leaves out what the server lacks")
    func indexTypeDropdownFiltersUnsupportedTypes() {
        func types(_ support: StructureServerSupport) -> [String] {
            StructureRowProvider.indexMenuOptions(
                columnIndex: StructureRowProvider.indexTypeColumn,
                index: .placeholder(),
                serverSupport: support
            )?.compactMap(\.sql) ?? []
        }
        #expect(!types(Self.legacyServer).isEmpty)
        #expect(!types(Self.legacyServer).contains("BRIN"))
        #expect(types(Self.legacyServer).contains("GIN"))
        #expect(types(.unrestricted).contains("BRIN"))
        let indexes = provider(tab: .indexes, support: Self.legacyServer)
        #expect(indexes.rowDependentDropdownColumns == [StructureRowProvider.indexTypeColumn])
        #expect(indexes.customDropdownOptions[StructureRowProvider.indexTypeColumn] == nil)
    }

    @Test("The adapter bridges what the connected server cannot honour")
    func adapterBridgesServerSupport() {
        let driver = StructureSupportStubDriver()
        driver.hiddenFields = [.generated, .generationExpression]
        driver.hiddenIndexTypes = ["BRIN"]
        let adapter = PluginDriverAdapter(
            connection: DatabaseConnection(name: "Test", type: .postgresql),
            pluginDriver: driver
        )
        let support = StructureServerSupport(driver: adapter)
        #expect(support.unsupportedColumnFields == [.generated, .generationExpression])
        #expect(support.unsupportedIndexTypes == ["BRIN"])
    }

    @Test("A server with no check constraints withdraws the Constraints tab and nothing else")
    func checkConstraintRefusalHidesOneTab() {
        let driver = StructureSupportStubDriver()
        driver.checkRefusal = "Check constraints need MySQL 8.0.16 or later."
        let adapter = PluginDriverAdapter(
            connection: DatabaseConnection(name: "Test", type: .mysql),
            pluginDriver: driver
        )
        let support = StructureServerSupport(driver: adapter)
        #expect(support.checkConstraintRefusal == "Check constraints need MySQL 8.0.16 or later.")
        #expect(!support.offers(.checkConstraints))
        for tab in StructureSection.allCases where tab != .checkConstraints {
            #expect(support.offers(tab), "\(tab)")
        }
        #expect(StructureServerSupport.unrestricted.offers(.checkConstraints))
    }

    @Test("The connected driver's refusal of a column reorder reaches the Structure tab, and nothing else does")
    func reorderRefusalComesFromTheDriver() {
        let driver = StructureSupportStubDriver()
        driver.reorderRefusal = "This server's release cannot change the column order."
        let adapter = PluginDriverAdapter(
            connection: DatabaseConnection(name: "Test", type: .oracle),
            pluginDriver: driver
        )
        let support = StructureServerSupport(driver: adapter)
        #expect(support.columnReorderRefusal == "This server's release cannot change the column order.")
        #expect(support.checkConstraintRefusal == nil)
        for tab in StructureSection.allCases {
            #expect(support.offers(tab), "\(tab)")
        }

        driver.reorderRefusal = nil
        #expect(StructureServerSupport(driver: adapter).columnReorderRefusal == nil)
        #expect(StructureServerSupport.unrestricted.columnReorderRefusal == nil)
    }

    @Test("A driver built before the hook existed restricts nothing")
    func defaultDriverRestrictsNothing() {
        let adapter = PluginDriverAdapter(
            connection: DatabaseConnection(name: "Test", type: .postgresql),
            pluginDriver: DefaultStructureStubDriver()
        )
        #expect(StructureServerSupport(driver: adapter) == .unrestricted)
        #expect(StructureServerSupport(driver: nil) == .unrestricted)
    }

    @Test("Parts is offered only for a driver whose plugin answers for its storage parts")
    func storagePartsFollowThePlugin() {
        let parts = PluginDriverAdapter(
            connection: DatabaseConnection(name: "Test", type: .postgresql),
            pluginDriver: StoragePartsStubDriver()
        )
        let plain = PluginDriverAdapter(
            connection: DatabaseConnection(name: "Test", type: .clickhouse),
            pluginDriver: DefaultStructureStubDriver()
        )
        #expect(StructureServerSupport(driver: parts).offersStorageParts)
        #expect(!StructureServerSupport(driver: plain).offersStorageParts)
    }
}
