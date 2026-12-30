//
//  PluginExportTypes.swift
//  TableProPluginKit
//

import Foundation

public struct PluginExportTable: Sendable {
    public let name: String
    public let databaseName: String
    public let schema: String?
    public let tableType: String
    public let optionValues: [Bool]

    /// What this item is. Defaults to `.table` for every caller that predates object scope, and is
    /// derived from `tableType` by the initializers that do not take one.
    public let kind: PluginExportObjectKind

    /// Whatever the driver needs to address this exact object again: a routine's oid or argument
    /// signature, a trigger's owning table. Opaque here, handed straight back to the driver.
    public let identity: String?

    /// The table a trigger fires for. Nil for every other kind.
    public let parentTable: String?

    /// Which rows and columns of this object to write. Unrestricted unless the user narrowed it.
    public let rowScope: PluginExportRowScope

    /// Columns a format reads with the rows and leaves out of its file, such as SQL's generated columns. Set by the
    /// format on the copy it streams, so the host counts none of their values in the file's warnings.
    public var unwrittenColumns: [String] = []

    /// Select-list items a format reads after the object's own columns, each with an alias, for what a value alone does
    /// not say, such as the type a `sql_variant` holds. Set by the format on the copy it streams. The rows end with them
    /// only when the stream's header does: a source that reads no SQL, or the driver's own export query, leaves them out.
    public var addedSelectItems: [String] = []

    /// The format reads `PluginStreamHeader.valueTypeColumns`, so the rows of a statement or a held result may end with
    /// them. Set by the format on the copy it streams.
    public var readsValueTypes = false

    public init(
        name: String,
        databaseName: String,
        tableType: String,
        optionValues: [Bool] = [],
        schema: String?,
        kind: PluginExportObjectKind,
        identity: String? = nil,
        parentTable: String? = nil,
        rowScope: PluginExportRowScope = .unrestricted
    ) {
        self.name = name
        self.databaseName = databaseName
        self.schema = schema
        self.tableType = tableType
        self.optionValues = optionValues
        self.kind = kind
        self.identity = identity
        self.parentTable = parentTable
        self.rowScope = rowScope
    }

    /// Kept at its exact published signature. Adding a parameter to it, even a defaulted one,
    /// replaces its mangled symbol and every already-built plugin fails to load.
    @_disfavoredOverload
    public init(
        name: String,
        databaseName: String,
        tableType: String,
        optionValues: [Bool] = [],
        schema: String?
    ) {
        self.name = name
        self.databaseName = databaseName
        self.schema = schema
        self.tableType = tableType
        self.optionValues = optionValues
        self.kind = PluginExportObjectKind.from(tableType: tableType)
        self.identity = nil
        self.parentTable = nil
        self.rowScope = .unrestricted
    }

    @_disfavoredOverload
    public init(name: String, databaseName: String, tableType: String, optionValues: [Bool] = []) {
        self.name = name
        self.databaseName = databaseName
        self.schema = nil
        self.tableType = tableType
        self.optionValues = optionValues
        self.kind = PluginExportObjectKind.from(tableType: tableType)
        self.identity = nil
        self.parentTable = nil
        self.rowScope = .unrestricted
    }

    public var qualifiedName: String {
        databaseName.isEmpty ? name : "\(databaseName).\(name)"
    }

    /// The container this table was grouped under: the export tree's group name where it named
    /// one, and the driver's own schema where it did not. Two tables in one export carry the
    /// same value only when they really sit together, so this is what qualifies a bare name.
    public var containerName: String? {
        guard databaseName.isEmpty else { return databaseName }
        guard let schema, !schema.isEmpty else { return nil }
        return schema
    }
}

public struct PluginExportOptionColumn: Sendable, Identifiable {
    public let id: String
    public let label: String
    public let width: CGFloat
    public let defaultValue: Bool

    public init(id: String, label: String, width: CGFloat, defaultValue: Bool = true) {
        self.id = id
        self.label = label
        self.width = width
        self.defaultValue = defaultValue
    }
}

public enum PluginExportError: LocalizedError {
    case fileWriteFailed(String)
    case encodingFailed
    case compressionFailed
    case exportFailed(String)

    public var errorDescription: String? {
        switch self {
        case .fileWriteFailed(let path):
            return "Failed to write file: \(path)"
        case .encodingFailed:
            return "Failed to encode content as UTF-8"
        case .compressionFailed:
            return "Failed to compress data"
        case .exportFailed(let message):
            return "Export failed: \(message)"
        }
    }
}

public struct PluginExportCancellationError: Error, LocalizedError {
    public init() {}
    public var errorDescription: String? { "Export cancelled" }
}

// `pg_sequences` reports NULL both before the first nextval and after setval(..., false), so the pair is read whole.
public struct PluginSequencePosition: Hashable, Sendable {
    public let lastValue: Int64
    public let isCalled: Bool

    public init(lastValue: Int64, isCalled: Bool) {
        self.lastValue = lastValue
        self.isCalled = isCalled
    }
}

public struct PluginSequenceInfo: Sendable {
    public let name: String
    public let ddl: String
    public let ownedByTable: String?
    public let ownedByColumn: String?
    public let schema: String?
    // An identity column's own sequence, which its table's DDL creates. PostgreSQL keeps a sequence in its owner's schema.
    public let isIdentity: Bool
    // The listed table's columns that take their value from it, through a default or as its identity.
    public let readingColumns: [String]
    // Nil where the account cannot read it. Set, `ddl` creates the sequence alone and the format sets the position.
    public let position: PluginSequencePosition?

    @_disfavoredOverload
    public init(
        name: String,
        ddl: String,
        ownedByTable: String? = nil,
        ownedByColumn: String? = nil,
        schema: String? = nil
    ) {
        self.init(
            name: name,
            ddl: ddl,
            ownedByTable: ownedByTable,
            ownedByColumn: ownedByColumn,
            schema: schema,
            isIdentity: false,
            readingColumns: [],
            position: nil
        )
    }

    public init(
        name: String,
        ddl: String,
        ownedByTable: String? = nil,
        ownedByColumn: String? = nil,
        schema: String? = nil,
        isIdentity: Bool = false,
        readingColumns: [String] = [],
        position: PluginSequencePosition? = nil
    ) {
        self.name = name
        self.ddl = ddl
        self.ownedByTable = ownedByTable
        self.ownedByColumn = ownedByColumn
        self.schema = schema
        self.isIdentity = isIdentity
        self.readingColumns = readingColumns
        self.position = position
    }
}

public struct PluginEnumTypeInfo: Sendable {
    public let name: String
    public let labels: [String]
    public let schema: String?

    public init(name: String, labels: [String], schema: String?) {
        self.name = name
        self.labels = labels
        self.schema = schema
    }

    @_disfavoredOverload
    public init(name: String, labels: [String]) {
        self.init(name: name, labels: labels, schema: nil)
    }
}

public struct ExportFormatResult: Sendable {
    /// Multiple files replaced the requested destination. The original path can still name an older file.
    public var wroteMultipleFiles = false

    public let warnings: [String]

    /// Facts about what the export wrote, as opposed to problems with it.
    ///
    /// A separate list because the two read differently and the summary alert keys off the difference:
    /// a non-empty `warnings` retitles the alert "Export completed with warnings", gives it the caution
    /// icon, and takes away its "Do not show this again" checkbox. An always-present fact put in there
    /// would brand every export a warning and leave the user unable to silence the alert again. Both
    /// appear in the alert's body, notes first, which is where the import and transfer summaries
    /// already put theirs.
    public let notes: [String]

    public init(warnings: [String] = [], notes: [String] = []) {
        self.warnings = warnings
        self.notes = notes
    }

    /// Kept at its exact published signature. Adding a parameter to it, even a defaulted one,
    /// replaces its mangled symbol and every already-built plugin fails to load.
    @_disfavoredOverload
    public init(warnings: [String] = []) {
        self.warnings = warnings
        notes = []
    }
}
