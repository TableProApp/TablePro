//
//  IndexDefinition.swift
//  TablePro
//
//  Represents an index definition for schema editing.
//

import Foundation
import TableProPluginKit

/// Index definition for schema modification (editable structure tab)
struct EditableIndexDefinition: Hashable, Codable, Identifiable {
    var id: UUID
    var name: String
    var columns: [String]
    var type: IndexType
    var isUnique: Bool
    var isPrimary: Bool
    var comment: String?
    var columnPrefixes: [String: Int]
    var whereClause: String?
    /// The entries of `columns` that are expressions, such as `lower(email)`, rather than column names.
    var expressions: [String]
    /// The columns stored beside the key and written as `INCLUDE`, which are not part of the key.
    var includedColumns: [String]
    // The entries of `columns` kept in descending order.
    var descendingColumns: [String]
    // A constraint owns the index, and `name` is the constraint's.
    var isConstraint: Bool
    // The schema that owns the index, where it isn't the table's.
    var schema: String?

    /// The server's own spellings of the method and key list and of `whereClause` for a
    /// `CREATE INDEX`, carried from the catalog read.
    ///
    /// The method and key spelling applies only while `type`, `columns`, `columnPrefixes`,
    /// `expressions` and `includedColumns` still hold what they were read with, and the predicate
    /// spelling only while `whereClause` does. So a rename keeps both, an edit to the condition keeps
    /// the keys, and an edit to the columns or the type writes the index from its fields. The pairs
    /// are stored rather than cleared on edit, so changing a field and changing it back restores the
    /// spelling.
    ///
    /// Not encoded. An index pasted from the clipboard can come from another connection, where
    /// `public.gin_trgm_ops` names a schema this one may not have.
    var ddlMethodAndKeys: String? { catalogKeys?.spelling(for: keyShape) }
    var ddlWhereClause: String? { catalogPredicate?.spelling(for: whereClause) }

    private var catalogKeys: CatalogSpelling<KeyShape>?
    private var catalogPredicate: CatalogSpelling<String>?

    private struct KeyShape: Hashable {
        let type: IndexType
        let columns: [String]
        let columnPrefixes: [String: Int]
        let expressions: [String]
        let includedColumns: [String]
    }

    private var keyShape: KeyShape {
        KeyShape(
            type: type,
            columns: columns,
            columnPrefixes: columnPrefixes,
            expressions: expressions,
            includedColumns: includedColumns
        )
    }

    private enum CodingKeys: String, CodingKey {
        case id, name, columns, type, isUnique, isPrimary, comment, columnPrefixes, whereClause
        case expressions, includedColumns, descendingColumns, isConstraint, schema
    }

    /// The kind of index the engine reports, such as `BTREE`, PostgreSQL's `SPGIST` and `HNSW`, SQL
    /// Server's `CLUSTERED` or ClickHouse's `DATA_SKIPPING`.
    ///
    /// Open, because the engine decides the vocabulary: a PostgreSQL access method comes from
    /// `pg_am` and an extension can add one. A closed list read every other type as `BTREE`, so an
    /// index written from its fields came back as a b-tree.
    ///
    /// Encoded as its raw value alone, the same JSON the closed list wrote.
    struct IndexType: RawRepresentable, Hashable, Sendable, Codable {
        let rawValue: String

        init(rawValue: String) {
            self.rawValue = rawValue.uppercased()
        }

        init(from decoder: Decoder) throws {
            self.init(rawValue: try String(from: decoder))
        }

        func encode(to encoder: Encoder) throws {
            try rawValue.encode(to: encoder)
        }

        static let btree = IndexType(rawValue: "BTREE")
        static let hash = IndexType(rawValue: "HASH")
        static let fulltext = IndexType(rawValue: "FULLTEXT")
        static let spatial = IndexType(rawValue: "SPATIAL")
        static let gin = IndexType(rawValue: "GIN")
        static let gist = IndexType(rawValue: "GIST")
        static let brin = IndexType(rawValue: "BRIN")
        static let spgist = IndexType(rawValue: "SPGIST")
        static let clustered = IndexType(rawValue: "CLUSTERED")
        static let nonclustered = IndexType(rawValue: "NONCLUSTERED")

        /// The types the structure editor offers for a new index, before a driver takes out the
        /// ones its server lacks.
        static let knownTypes: [IndexType] = [.btree, .hash, .fulltext, .spatial, .gin, .gist, .brin, .spgist]

        /// Whether the index is the one SQL Server keeps the table's rows in, `CLUSTERED` or
        /// `CLUSTERED COLUMNSTORE`. A table has at most one.
        var ordersTableRows: Bool {
            self == .clustered || rawValue.hasPrefix("CLUSTERED ")
        }
    }

    init(
        id: UUID,
        name: String,
        columns: [String],
        type: IndexType,
        isUnique: Bool,
        isPrimary: Bool,
        comment: String?,
        columnPrefixes: [String: Int] = [:],
        whereClause: String? = nil,
        expressions: [String] = [],
        includedColumns: [String] = [],
        ddlMethodAndKeys: String? = nil,
        ddlWhereClause: String? = nil,
        descendingColumns: [String] = [],
        isConstraint: Bool = false,
        schema: String? = nil
    ) {
        self.id = id
        self.name = name
        self.columns = columns
        self.type = type
        self.isUnique = isUnique
        self.isPrimary = isPrimary
        self.comment = comment
        self.columnPrefixes = columnPrefixes
        self.whereClause = whereClause
        self.expressions = expressions
        self.includedColumns = includedColumns
        self.descendingColumns = descendingColumns
        self.isConstraint = isConstraint
        self.schema = schema
        let shape = KeyShape(
            type: type,
            columns: columns,
            columnPrefixes: columnPrefixes,
            expressions: expressions,
            includedColumns: includedColumns
        )
        self.catalogKeys = ddlMethodAndKeys.map { CatalogSpelling(value: shape, spelling: $0) }
        if let whereClause, let ddlWhereClause {
            self.catalogPredicate = CatalogSpelling(value: whereClause, spelling: ddlWhereClause)
        }
    }

    /// `expressions` and `includedColumns` are read only if present, so an index copied by a build
    /// that predates them still pastes.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            id: try container.decode(UUID.self, forKey: .id),
            name: try container.decode(String.self, forKey: .name),
            columns: try container.decode([String].self, forKey: .columns),
            type: try container.decode(IndexType.self, forKey: .type),
            isUnique: try container.decode(Bool.self, forKey: .isUnique),
            isPrimary: try container.decode(Bool.self, forKey: .isPrimary),
            comment: try container.decodeIfPresent(String.self, forKey: .comment),
            columnPrefixes: try container.decode([String: Int].self, forKey: .columnPrefixes),
            whereClause: try container.decodeIfPresent(String.self, forKey: .whereClause),
            expressions: try container.decodeIfPresent([String].self, forKey: .expressions) ?? [],
            includedColumns: try container.decodeIfPresent([String].self, forKey: .includedColumns) ?? [],
            descendingColumns: try container.decodeIfPresent([String].self, forKey: .descendingColumns) ?? [],
            isConstraint: try container.decodeIfPresent(Bool.self, forKey: .isConstraint) ?? false,
            schema: try container.decodeIfPresent(String.self, forKey: .schema)
        )
    }

    /// For an index said again in another engine's words, where none of this server's spellings name
    /// anything the target has.
    mutating func dropCatalogSpellings() {
        catalogKeys = nil
        catalogPredicate = nil
    }

    // PostgreSQL's `NULLS FIRST` or `NULLS LAST` beside each key, which no field holds. Nil without its spelling.
    var keyNullsOrder: [String]? {
        guard let ddlMethodAndKeys else { return nil }
        let parts = ddlMethodAndKeys.contains(" NULLS ") ? spelledKeyParts : []
        return columns.indices.map { Self.nullsOrder(of: parts[safe: $0] ?? "") }
    }

    // What the server's spelling says and no field does, such as `COLLATE "C"`, `NULLS LAST` or an operator class.
    // `edited` is written from its fields and would lose it. Another type has other operator classes, and no order.
    func clausesLost(by edited: EditableIndexDefinition) -> [String] {
        guard let ddlMethodAndKeys, edited.ddlMethodAndKeys == nil, edited.type == type else { return [] }
        var clauses = zip(columns, spelledKeyParts)
            .filter { column, _ in edited.columns.contains(column) }
            .map { clause(besides: $0, in: $1) }
        if edited.isUnique, ddlMethodAndKeys.contains(") NULLS NOT DISTINCT") { clauses.append("NULLS NOT DISTINCT") }
        return clauses.filter { !$0.isEmpty }
    }

    private func clause(besides column: String, in part: String) -> String {
        let nullsOrder = Self.nullsOrder(of: part)
        let body = String(part.dropLast(nullsOrder.count)).trimmingCharacters(in: .whitespaces)
        let sorted = SQLIndexKeyList.withoutSortOrder(body, lexicalFeatures: spellingFeatures)
        let doubled = column.replacingOccurrences(of: "\"", with: "\"\"", options: .literal)
        let names = expressions.contains(column) ? [] : [column, "\"\(doubled)\"", "`\(column)`", "[\(column)]"]
        let name = names.first { sorted.range(of: "\($0) ", options: [.anchored, .caseInsensitive]) != nil }
        let beside = name.map { sorted.dropFirst($0.count).trimmingCharacters(in: .whitespaces) } ?? ""
        return [beside, nullsOrder].filter { !$0.isEmpty }.joined(separator: " ")
    }

    private static func nullsOrder(of part: String) -> String {
        ["NULLS FIRST", "NULLS LAST"].first { part.hasSuffix(" \($0)") } ?? ""
    }

    private var spelledKeyParts: [String] {
        guard let ddlMethodAndKeys,
              let parts = SQLIndexKeyList.statement(ddlMethodAndKeys, lexicalFeatures: spellingFeatures)?.keyParts,
              parts.count == columns.count else { return [] }
        return parts
    }

    // PostgreSQL's spelling starts with the access method, MySQL's and SQLite's with the keys.
    private var spellingFeatures: SQLLexicalFeatures {
        ddlMethodAndKeys?.hasPrefix("USING ") == true
            ? [.escapeStringPrefix, .taggedDollarQuotes]
            : [.backtickQuotes, .bracketQuotedIdentifiers]
    }

    // For a server that reads `DESC` and keeps every key ascending.
    mutating func dropKeyOrder() {
        guard !descendingColumns.isEmpty else { return }
        descendingColumns = []
        catalogKeys = nil
    }

    /// The column names the table must have for this index: its key columns that are not expressions,
    /// then its `INCLUDE` columns.
    var referencedColumnNames: [String] {
        columns.filter { !expressions.contains($0) } + includedColumns
    }

    /// Create a placeholder index for adding new indexes
    static func placeholder() -> EditableIndexDefinition {
        EditableIndexDefinition(
            id: UUID(),
            name: "",
            columns: [],
            type: .btree,
            isUnique: false,
            isPrimary: false,
            comment: nil,
            columnPrefixes: [:],
            whereClause: nil
        )
    }

    /// Check if this definition is valid (not a placeholder)
    var isValid: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty &&
            !columns.isEmpty
    }

    /// Create from existing IndexInfo
    static func from(_ indexInfo: IndexInfo) -> EditableIndexDefinition {
        EditableIndexDefinition(
            id: indexInfo.id,
            name: indexInfo.name,
            columns: indexInfo.columns,
            type: IndexType(rawValue: indexInfo.type),
            isUnique: indexInfo.isUnique,
            isPrimary: indexInfo.isPrimary,
            comment: nil,
            columnPrefixes: indexInfo.columnPrefixes ?? [:],
            whereClause: indexInfo.whereClause,
            expressions: indexInfo.expressions ?? [],
            includedColumns: indexInfo.includedColumns ?? [],
            ddlMethodAndKeys: indexInfo.ddlMethodAndKeys,
            ddlWhereClause: indexInfo.ddlWhereClause,
            descendingColumns: indexInfo.descendingColumns ?? [],
            isConstraint: indexInfo.isConstraint,
            schema: indexInfo.schema
        )
    }

    // `asRead` is for an index the server holds: a unique constraint it has not validated can sit on an index that
    // isn't unique, and is still dropped as a constraint. One to be written from the fields is a constraint only
    // while they say unique.
    func toPlugin(asRead: Bool = false) -> PluginIndexDefinition {
        PluginIndexDefinition(
            name: name, columns: columns, isUnique: isUnique, indexType: type.rawValue,
            columnPrefixes: columnPrefixes.isEmpty ? nil : columnPrefixes,
            whereClause: whereClause,
            expressions: expressions.isEmpty ? nil : expressions,
            includedColumns: includedColumns.isEmpty ? nil : includedColumns,
            ddlMethodAndKeys: ddlMethodAndKeys,
            ddlWhereClause: ddlWhereClause,
            descendingColumns: orderedDescending,
            isConstraint: isConstraint && (asRead || isUnique || isPrimary),
            schema: schema
        )
    }

    // A column taken out of the key takes its order with it.
    private var orderedDescending: [String]? {
        let kept = columns.filter(descendingColumns.contains)
        return kept.isEmpty ? nil : kept
    }

    /// Convert back to IndexInfo
    func toIndexInfo() -> IndexInfo {
        IndexInfo(
            name: name,
            columns: columns,
            isUnique: isUnique,
            isPrimary: isPrimary,
            type: type.rawValue,
            columnPrefixes: columnPrefixes.isEmpty ? nil : columnPrefixes,
            whereClause: whereClause,
            expressions: expressions.isEmpty ? nil : expressions,
            includedColumns: includedColumns.isEmpty ? nil : includedColumns,
            ddlMethodAndKeys: ddlMethodAndKeys,
            ddlWhereClause: ddlWhereClause,
            descendingColumns: orderedDescending,
            isConstraint: isConstraint,
            schema: schema
        )
    }

    /// A copy under a fresh identity, for paste and duplicate. Assigning `id` rather than
    /// re-listing every property is what stops a newly added field being silently dropped here.
    func withNewIdentity() -> EditableIndexDefinition {
        var copy = self
        copy.id = UUID()
        return copy.besideItsTable()
    }

    // For an index written on another table: the schema it was read from is the source's, or on another server.
    func besideItsTable() -> EditableIndexDefinition {
        var copy = self
        copy.schema = nil
        return copy
    }

    /// A copy under a fresh identity for a paste into a table on `target`, copied from a table on
    /// `source`.
    ///
    /// Expressions and `INCLUDE` columns are the source engine's SQL, and a writer for another engine
    /// cannot say either: it quotes an expression as a column name, which the server refuses on save,
    /// and leaves `INCLUDE` out without a word. So a paste that crosses engines, on the line Copy To
    /// draws with `SQLTypeFamily.needsTranslation`, keeps each expression as a plain entry that the
    /// column check names before anything runs, and leaves the `INCLUDE` columns behind as Copy To
    /// does. A `nil` source is a copy made by a build that wrote neither field.
    ///
    /// The type is decided the way Copy To decides it whenever the database types differ, so a
    /// Redshift `DISTKEY` never reaches a PostgreSQL `USING` clause. Where the target has no index of
    /// that kind the copied type stays, so the target's driver judges it at save: PostgreSQL refuses
    /// `FULLTEXT` before anything runs, where a b-tree over the same text column is created and then
    /// refuses every row whose key outgrows a b-tree entry.
    func pasted(from source: DatabaseType?, into target: DatabaseType) -> EditableIndexDefinition {
        var copy = withNewIdentity()
        if let source {
            copy.type = CrossEngineIndexTranslator.resolvedType(type, from: source, to: target) ?? type
        }
        if let source, !SQLTypeFamily.needsTranslation(from: source, to: target) {
            return copy
        }
        copy.expressions = []
        copy.includedColumns = []
        copy.descendingColumns = []
        copy.isConstraint = false
        return copy
    }
}
