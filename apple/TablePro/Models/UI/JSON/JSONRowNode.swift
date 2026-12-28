//
//  JSONRowNode.swift
//  TablePro
//
//  Immutable tree a single result row is rendered from in the JSON inspector.
//

import Foundation
import TableProPluginKit

struct JSONNodePath: Hashable, Sendable {
    let components: [String]

    static let root = JSONNodePath(components: [])

    func appending(_ component: String) -> JSONNodePath {
        JSONNodePath(components: components + [component])
    }

    var rawValue: String {
        components.joined(separator: "\u{001F}")
    }

    var depth: Int { components.count }
}

enum JSONNodeKey: Equatable, Sendable {
    case root
    case name(String)
    case index(Int)

    var text: String? {
        switch self {
        case .root: nil
        case .name(let name): name
        case .index: nil
        }
    }
}

enum JSONScalar: Equatable, Sendable {
    case string(String)
    case number(String)
    case bool(Bool)
    case null
    case binary(Data)

    var searchableText: String {
        switch self {
        case .string(let text): text
        case .number(let text): text
        case .bool(let flag): flag ? "true" : "false"
        case .null: "null"
        case .binary: ""
        }
    }
}

// One foreign key and what a row holds in it. `ForeignKeyInfo` can't stand in: it takes a fresh UUID into `==`, and a
// node tree has to diff cleanly.
struct JSONForeignKeyRef: Hashable, Sendable {
    // Another column of the same constraint. Its value is nil where the result doesn't have the column.
    struct Sibling: Hashable, Sendable {
        let column: String
        let referencedColumn: String
        let columnTypeName: String?
        let value: PluginCellValue?
    }

    let column: String
    let referencedTable: String
    let referencedDatabase: String?
    let referencedSchema: String?
    let referencedColumn: String
    // The type `column` was read as. The referenced row is looked up by a value of it, and Oracle holds both to one type.
    let columnTypeName: String?
    let siblings: [Sibling]

    init(
        column: String,
        referencedTable: String,
        referencedDatabase: String? = nil,
        referencedSchema: String?,
        referencedColumn: String,
        columnTypeName: String? = nil,
        siblings: [Sibling] = []
    ) {
        self.column = column
        self.referencedTable = referencedTable
        self.referencedDatabase = referencedDatabase
        self.referencedSchema = referencedSchema
        self.referencedColumn = referencedColumn
        self.columnTypeName = columnTypeName
        self.siblings = siblings
    }

    init(_ info: ForeignKeyInfo, columnTypeNames: [String: String] = [:], cell: (String) -> PluginCellValue?) {
        self.init(
            column: info.column,
            referencedTable: info.referencedTable,
            referencedDatabase: info.referencedDatabase,
            referencedSchema: info.referencedSchema,
            referencedColumn: info.referencedColumn,
            columnTypeName: columnTypeNames[info.column],
            siblings: info.siblings.map {
                Sibling(
                    column: $0.column,
                    referencedColumn: $0.referencedColumn,
                    columnTypeName: columnTypeNames[$0.column],
                    value: cell($0.column)
                )
            }
        )
    }

    static func references(
        _ foreignKeys: [String: ForeignKeyInfo],
        columnTypeNames: [String: String],
        cell: (String) -> PluginCellValue?
    ) -> [String: JSONForeignKeyRef] {
        foreignKeys.mapValues { JSONForeignKeyRef($0, columnTypeNames: columnTypeNames, cell: cell) }
    }

    // A NULL in any column of the constraint, and the row references nothing.
    var nullSibling: Sibling? {
        siblings.first { $0.value == .some(.null) }
    }

    var qualifiedTable: String {
        guard let referencedSchema, !referencedSchema.isEmpty else { return referencedTable }
        return "\(referencedSchema).\(referencedTable)"
    }
}

enum JSONNodeValue: Equatable, Sendable {
    case scalar(JSONScalar)
    case object([JSONRowNode])
    case array([JSONRowNode])
    /// A scalar the referenced row can be fetched for. Children arrive from the fetch, not from here.
    case foreignKey(JSONForeignKeyRef, JSONScalar)
}

struct JSONRowNode: Identifiable, Equatable, Sendable {
    let path: JSONNodePath
    let key: JSONNodeKey
    let value: JSONNodeValue

    var id: String { path.rawValue }

    var children: [JSONRowNode] {
        switch value {
        case .object(let nodes), .array(let nodes): nodes
        case .scalar, .foreignKey: []
        }
    }

    var isContainer: Bool {
        switch value {
        case .object, .array: true
        case .scalar, .foreignKey: false
        }
    }

    var foreignKey: JSONForeignKeyRef? {
        guard case .foreignKey(let ref, _) = value else { return nil }
        return ref
    }

    var scalar: JSONScalar? {
        switch value {
        case .scalar(let scalar): scalar
        case .foreignKey(_, let scalar): scalar
        case .object, .array: nil
        }
    }
}
