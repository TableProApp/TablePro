//
//  StructureServerSupport.swift
//  TablePro
//

import Foundation
import TableProPluginKit

struct StructureServerSupport: Equatable, Sendable {
    let unsupportedColumnFields: Set<StructureColumnField>
    let unsupportedIndexTypes: Set<String>

    // The engine's flags describe its newest release; MySQL before 8.0.16 and MariaDB before 10.2.1 discard a CHECK.
    let checkConstraintRefusal: String?

    // The engine reorders columns, but not on the connected server's release.
    let columnReorderRefusal: String?

    let offersStorageParts: Bool
    let offersTableAccess: Bool

    static let unrestricted = StructureServerSupport(unsupportedColumnFields: [], unsupportedIndexTypes: [])

    init(
        unsupportedColumnFields: Set<StructureColumnField>,
        unsupportedIndexTypes: Set<String>,
        checkConstraintRefusal: String? = nil,
        columnReorderRefusal: String? = nil,
        offersStorageParts: Bool = false,
        offersTableAccess: Bool = false
    ) {
        self.unsupportedColumnFields = unsupportedColumnFields
        self.unsupportedIndexTypes = Set(unsupportedIndexTypes.map { $0.uppercased() })
        self.checkConstraintRefusal = checkConstraintRefusal
        self.columnReorderRefusal = columnReorderRefusal
        self.offersStorageParts = offersStorageParts
        self.offersTableAccess = offersTableAccess
    }

    init(driver: (any DatabaseDriver)?) {
        guard let driver else {
            self = .unrestricted
            return
        }
        self.init(
            unsupportedColumnFields: driver.unsupportedStructureColumnFields,
            unsupportedIndexTypes: driver.unsupportedIndexTypes,
            checkConstraintRefusal: driver.checkConstraintRefusal,
            columnReorderRefusal: driver.plugin?.schemaOperationRefusal(.reorderColumns),
            offersStorageParts: driver.plugin is any PluginStorageParts,
            offersTableAccess: driver.plugin is any PluginTableAccess
        )
    }

    @MainActor
    static func forConnection(_ connectionId: UUID) -> StructureServerSupport {
        StructureServerSupport(driver: DatabaseManager.shared.driver(for: connectionId))
    }

    func offers(_ field: StructureColumnField) -> Bool {
        !unsupportedColumnFields.contains(field)
    }

    // Exhaustive on purpose: a new tab has to state whether this server can refuse it.
    func offers(_ tab: StructureSection) -> Bool {
        switch tab {
        case .checkConstraints:
            return checkConstraintRefusal == nil
        case .columns, .indexes, .foreignKeys:
            return true
        }
    }

    func offeredIndexTypes(
        from types: [EditableIndexDefinition.IndexType]
    ) -> [EditableIndexDefinition.IndexType] {
        types.filter { !unsupportedIndexTypes.contains($0.rawValue) }
    }

    // The index's own type is kept when the server does not offer it, or a `CLUSTERED` or `HNSW` row shows no selection.
    func indexTypeChoices(
        keeping current: EditableIndexDefinition.IndexType
    ) -> [EditableIndexDefinition.IndexType] {
        let offered = offeredIndexTypes(from: EditableIndexDefinition.IndexType.knownTypes)
        return offered.contains(current) ? offered : offered + [current]
    }
}
