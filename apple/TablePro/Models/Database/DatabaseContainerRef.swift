//
//  DatabaseContainerRef.swift
//  TablePro
//

import Foundation

struct DatabaseContainerRef: Hashable, Identifiable, Sendable {
    enum Kind: Hashable, Sendable {
        case database
        case schema
    }

    let kind: Kind
    // Nil on an engine with no database. Optional so it matches an equally optional active database.
    let database: String?
    let schema: String?
    let isSystem: Bool

    // Each name as its bytes: String equality makes two spellings a server keeps apart one row.
    var id: String {
        switch kind {
        case .database: "database\u{1}\(Self.idPart(database))"
        case .schema: "schema\u{1}\(Self.idPart(database))\u{1}\(Self.idPart(schema))"
        }
    }

    private static func idPart(_ name: String?) -> String {
        CatalogName(name ?? "").exactKey
    }

    var name: String {
        switch kind {
        case .database: database ?? ""
        case .schema: schema ?? database ?? ""
        }
    }

    static func database(_ name: String, isSystem: Bool = false) -> DatabaseContainerRef {
        DatabaseContainerRef(kind: .database, database: name, schema: nil, isSystem: isSystem)
    }

    static func schema(database: String?, schema: String, isSystem: Bool = false) -> DatabaseContainerRef {
        DatabaseContainerRef(kind: .schema, database: database, schema: schema, isSystem: isSystem)
    }

    // A database covers every schema inside it, so exporting a database selects all of its schemas.
    func covers(_ other: DatabaseContainerRef) -> Bool {
        // A connection with no database reaches here as nil from the sidebar and as "" from the connection itself.
        guard CatalogName.same(database ?? "", other.database ?? "") else { return false }
        switch kind {
        case .database: return true
        case .schema: return other.kind == .schema && CatalogName.same(schema, other.schema)
        }
    }

    // As `id` reads it: nil and "" are one name, and a database ignores its schema.
    static func == (lhs: DatabaseContainerRef, rhs: DatabaseContainerRef) -> Bool {
        guard lhs.kind == rhs.kind, CatalogName.same(lhs.database ?? "", rhs.database ?? "") else { return false }
        return lhs.kind == .database || CatalogName.same(lhs.schema ?? "", rhs.schema ?? "")
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(kind)
        CatalogName.hash(database ?? "", into: &hasher)
        if kind == .schema {
            CatalogName.hash(schema ?? "", into: &hasher)
        }
    }
}

extension [DatabaseContainerRef] {
    var sortedByName: [DatabaseContainerRef] {
        sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    func matching(kind: DatabaseContainerRef.Kind) -> [DatabaseContainerRef] {
        filter { $0.kind == kind }
    }
}
