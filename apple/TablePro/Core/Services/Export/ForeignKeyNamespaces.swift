//
//  ForeignKeyNamespaces.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Where a key that points at one of the run's tables can come from: their own schema, or their database where the
// engine has no schemas, and the others next to it.
internal struct ForeignKeyNamespaces: Equatable, Sendable {
    internal let own: String?
    internal let others: [String]

    // PostgreSQL keeps shop and "Shop" apart, so a name in another case is the run's own only where no other has it.
    internal init(own: String?, listed: [String]) {
        self.own = own
        let isListed = listed.contains { CatalogName.same($0, own) }
        others = listed.filter { isListed ? !CatalogName.same($0, own) : !ObjectCopyNamespace.isSame($0, own) }
    }

    internal func isOwn(_ name: String) -> Bool {
        guard let own else { return true }
        if CatalogName.same(name, own) { return true }
        return ObjectCopyNamespace.isSame(name, own) && !others.contains { CatalogName.same($0, name) }
    }

    internal func pointsHere(_ key: ForeignKeyInfo, fromOwnNamespace: Bool) -> Bool {
        guard key.referencedDatabase == nil else { return false }
        guard let name = key.referencedSchema?.nilIfEmpty else { return fromOwnNamespace }
        return isOwn(name)
    }

    // MySQL holds a key across databases, and an engine with schemas across those.
    @MainActor
    internal static func read(own: String?, on driver: DatabaseDriver) async throws -> ForeignKeyNamespaces {
        let type = driver.connection.type
        let system: [String]
        let listed: [String]
        if TransactionEngineFamily.of(type) == .mysql {
            system = PluginManager.shared.systemDatabaseNames(for: type)
            listed = try await driver.fetchDatabases()
        } else if EngineNamespaceSlot(databaseType: type) == .schema, SQLTypeFamily.of(type) != .sqlite {
            system = PluginManager.shared.systemSchemaNames(for: type)
            listed = try await driver.fetchSchemas()
        } else {
            return ForeignKeyNamespaces(own: own, listed: [])
        }
        return ForeignKeyNamespaces(own: own, listed: listed.filter { name in
            !system.contains { $0.caseInsensitiveCompare(name) == .orderedSame }
        })
    }
}
