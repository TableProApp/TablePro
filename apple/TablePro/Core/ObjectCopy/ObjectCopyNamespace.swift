//
//  ObjectCopyNamespace.swift
//  TablePro
//
//  The name an engine qualifies its objects with.
//
//  Not the same question as "which schema is selected". MySQL and MariaDB have
//  no schemas at all, yet `information_schema` reports the database in the
//  schema column, so their foreign keys, routines and triggers come back
//  qualified by the database name and their DDL is written that way. Reading
//  `endpoint.schema` there answers nil, which silently dropped every foreign
//  key edge from the dependency sort and made the same-namespace test that
//  guards definition copying compare nil against nil on two different
//  databases.
//

import Foundation
import TableProPluginKit

internal enum ObjectCopyNamespace {
    /// What this engine calls the namespace of the objects at `endpoint`.
    ///
    /// A schema where the engine has schemas, the database where it has databases but no schemas,
    /// and nothing at all where it has neither. The choice itself is `EngineNamespaceSlot`, shared
    /// with every other caller that has to make it, so a capability change cannot move one of them
    /// and leave the other behind.
    internal static func name(
        for endpoint: DatabaseEndpoint,
        supportsSchemas: Bool,
        supportsDatabases: Bool
    ) -> String? {
        switch EngineNamespaceSlot(supportsSchemas: supportsSchemas, supportsDatabases: supportsDatabases) {
        case .schema:
            return endpoint.schema?.nilIfEmpty
        case .database:
            return endpoint.database.nilIfEmpty
        case .unqualified:
            return nil
        }
    }

    /// Whether two endpoints put their objects in the same namespace, which is what decides
    /// whether a definition written against the source resolves the same way in the target.
    /// Case folded as `ObjectCopyPlanner.sameFolded` folds a name: by bytes otherwise, and never across `K` and
    /// Kelvin `\u{212A}`, which PostgreSQL keeps as two schemas.
    internal static func isSame(_ lhs: String?, _ rhs: String?) -> Bool {
        ObjectCopyPlanner.sameFolded(lhs ?? "", rhs ?? "")
    }
}

@MainActor
internal extension ObjectCopyNamespace {
    static func name(for endpoint: DatabaseEndpoint) -> String? {
        name(
            for: endpoint,
            supportsSchemas: PluginManager.shared.supportsSchemaSwitching(for: endpoint.databaseType),
            supportsDatabases: PluginManager.shared.supportsDatabaseSwitching(for: endpoint.databaseType)
        )
    }
}
