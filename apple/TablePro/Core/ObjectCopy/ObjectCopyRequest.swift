//
//  ObjectCopyRequest.swift
//  TablePro
//
//  What the user asked to copy, where to, and how.
//
//  A copy is not a comparison run against an empty target. Comparing would
//  materialise one INSERT statement per row before anything ran, which is the
//  cost this feature exists to avoid, so the request carries the objects
//  directly and the runner streams their rows.
//

import Foundation
import TableProPluginKit

// Which halves of an object take part.
internal enum ObjectCopyContent: String, CaseIterable, Hashable, Sendable {
    case structure
    case data
    case structureAndData

    internal var includesStructure: Bool { self != .data }
    internal var includesData: Bool { self != .structure }

    internal var displayName: String {
        switch self {
        case .structure: return String(localized: "Structure only")
        case .data: return String(localized: "Data only")
        case .structureAndData: return String(localized: "Structure and data")
        }
    }
}

// What to do about an object the target already has.
// There is no silent default here. Overwriting is a drop, and appending into a table whose rows
// are already there duplicates them, so the choice is made before the run rather than guessed.
internal enum ObjectCopyExistingPolicy: String, CaseIterable, Hashable, Sendable {
    case skip
    case replace
    case appendData

    internal var displayName: String {
        switch self {
        case .skip: return String(localized: "Skip it")
        case .replace: return String(localized: "Replace it")
        case .appendData: return String(localized: "Add rows to it")
        }
    }

    // Only `replace` drops what the target already has.
    internal var dropsTargetObject: Bool { self == .replace }
}

// Where the copy is written.
internal enum ObjectCopyDestination: Hashable, Sendable {
    // A database that is already there. The endpoint names it, including its schema where the
    // engine has schemas.
    case existing(DatabaseEndpoint)
    // A database this run creates first, on the connection `base` reaches. `values` are the
    // answers to the driver's own `createDatabaseFormSpec`, so charset and collation are the
    // user's rather than the server's default.
    case newDatabase(base: DatabaseEndpoint, name: String, values: [String: String])

    // The database the objects land in, which for a new database is the one about to be created.
    internal var endpoint: DatabaseEndpoint {
        switch self {
        case .existing(let endpoint): return endpoint
        case .newDatabase(let base, let name, _): return base.withDatabase(name)
        }
    }

    internal var createsDatabase: Bool {
        guard case .newDatabase = self else { return false }
        return true
    }
}

internal enum ObjectCopyPreselection: Hashable, Sendable {
    case wholeScope
    case objects([ObjectCopySelection])
}

// Not keyed on the name alone: overloads like `f(integer)` and `f(text)`, and same-named triggers, are separate.
internal struct ObjectCopySelection: Hashable, Identifiable, Sendable {
    internal let kind: CompareObjectKind
    internal let name: String
    internal let schema: String?
    // A routine's argument list, which is what tells two overloads apart. Nil for every kind that
    // cannot be overloaded.
    internal let signature: String?
    // The table a trigger hangs off. Nil for everything else.
    internal let owner: String?

    internal init(
        kind: CompareObjectKind,
        name: String,
        schema: String?,
        signature: String? = nil,
        owner: String? = nil
    ) {
        self.kind = kind
        self.name = name
        self.schema = schema
        self.signature = signature
        self.owner = owner
    }

    // By bytes: a server keeps apart two spellings of a name String equates, so a set of ids must too.
    internal var id: String {
        [kind.rawValue, schema ?? "", name, signature ?? "", owner ?? ""]
            .map { CatalogName($0).exactKey.replacingOccurrences(of: "\u{1F}", with: "\u{1F}\u{1F}", options: .literal) }
            .joined(separator: "\u{1F}")
    }

    // By bytes, as `id`, so a set or a dictionary keyed by selections keeps two spellings of a name apart.
    internal static func == (lhs: ObjectCopySelection, rhs: ObjectCopySelection) -> Bool {
        lhs.kind == rhs.kind
            && CatalogName.same(lhs.name, rhs.name)
            && CatalogName.same(lhs.schema, rhs.schema)
            && CatalogName.same(lhs.signature, rhs.signature)
            && CatalogName.same(lhs.owner, rhs.owner)
    }

    internal func hash(into hasher: inout Hasher) {
        hasher.combine(kind)
        CatalogName.hash(name, into: &hasher)
        for part in [schema, signature, owner] {
            CatalogName.hash(part, into: &hasher)
        }
    }

    internal var qualifiedName: String {
        guard let schema, !schema.isEmpty else { return name }
        return "\(schema).\(name)"
    }

    // What the object list shows. A bare name is ambiguous exactly where the identity needed the
    // extra part, so the row carries it too.
    internal var displayName: String {
        if let signature, !signature.isEmpty { return "\(name)\(signature)" }
        if let owner, !owner.isEmpty {
            return String(format: String(localized: "%1$@ on %2$@"), name, owner)
        }
        return name
    }
}

internal struct ObjectCopyRequest: Sendable {
    internal let source: DatabaseEndpoint
    internal let destination: ObjectCopyDestination
    internal let objects: [ObjectCopySelection]
    internal let content: ObjectCopyContent
    internal let existingPolicy: ObjectCopyExistingPolicy
    internal let errorHandling: ImportErrorHandling
    internal let wrapEachTableInTransaction: Bool
    // Keyed by `ObjectCopySelection.id`. Rows only: carrying `PluginExportRowScope.columns` would make a structure
    // copy's table and INSERT disagree.
    internal let rowScopes: [String: PluginExportRowScope]
    // Source column to target column, keyed by `ObjectCopySelection.id`, for a table the copy adds rows to. Absent
    // means the columns pair by name.
    internal let columnMappings: [String: [String: String]]
    // Add rows to it, with the target's rows deleted first: the policy the table transfer offered.
    internal let emptiesExistingTables: Bool

    internal init(
        source: DatabaseEndpoint,
        destination: ObjectCopyDestination,
        objects: [ObjectCopySelection],
        content: ObjectCopyContent,
        existingPolicy: ObjectCopyExistingPolicy,
        errorHandling: ImportErrorHandling = .stopAndRollback,
        wrapEachTableInTransaction: Bool = true,
        rowScopes: [String: PluginExportRowScope] = [:],
        columnMappings: [String: [String: String]] = [:],
        emptiesExistingTables: Bool = false
    ) {
        self.source = source
        self.destination = destination
        self.objects = objects
        self.content = content
        self.existingPolicy = existingPolicy
        self.errorHandling = errorHandling
        self.wrapEachTableInTransaction = wrapEachTableInTransaction
        self.rowScopes = rowScopes
        self.columnMappings = columnMappings
        self.emptiesExistingTables = emptiesExistingTables
    }

    // The rows this table contributes, with the column subset dropped so the scope can only ever
    // narrow rows.
    internal func rowScope(for selection: ObjectCopySelection) -> PluginExportRowScope? {
        guard let scope = rowScopes[selection.id], !scope.isUnrestricted else { return nil }
        return PluginExportRowScope(filter: scope.filter, rowLimit: scope.rowLimit)
    }

    internal var target: DatabaseEndpoint { destination.endpoint }

    // Only Stop and roll back promises an untouched target. PostgreSQL commits an aborted transaction as a ROLLBACK,
    // so the other modes commit each batch.
    internal var runsDataInOneTransaction: Bool {
        wrapEachTableInTransaction && errorHandling == .stopAndRollback
    }

    internal var tables: [ObjectCopySelection] {
        objects.filter { $0.kind.carriesRows }
    }

    internal var sourceDefinedObjects: [ObjectCopySelection] {
        objects.filter { $0.kind.isSourceDefined }
    }
}
