//
//  CatalogName+DatabaseScope.swift
//  TablePro
//

import Foundation

extension DatabaseScope {
    // A scope's own == leaves its names to String, which equates two schemas a server keeps apart.
    struct CatalogKey: Hashable, Sendable {
        let connectionId: UUID
        let database: CatalogName
        let schema: CatalogName?
    }

    var catalogKey: CatalogKey {
        CatalogKey(connectionId: connectionId, database: CatalogName(database), schema: schema.map { CatalogName($0) })
    }
}
