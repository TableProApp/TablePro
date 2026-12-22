//
//  PostgreSQLColumnClauses.swift
//  PostgreSQLDriverPlugin
//
//  What a column definition writes for its type, its collation, its default and its generation
//  expression. Pure, so the choice between the server's own spelling and the classified one is
//  pinned by a test without loading the driver.
//

import Foundation
import TableProPluginKit

nonisolated enum PostgreSQLColumnClauses {
    // `ddlSpelling` first: it names the type's schema and keeps its modifier, where `dataType` says `geometry` or
    // `ENUM`. The serial rewrite runs on either, so a catalog `bigint` becomes `BIGSERIAL` as a typed `BIGINT` does.
    static func type(for column: PluginColumnDefinition, hasIdentityColumns: Bool = true) -> String {
        let declared = column.ddlSpelling ?? column.dataType
        guard column.autoIncrement, identityKind(of: column, hasIdentityColumns: hasIdentityColumns) == nil else {
            return declared
        }
        return bigIntegerSpellings.contains(declared.uppercased()) ? "BIGSERIAL" : "SERIAL"
    }

    // Nil for a serial: an auto-increment column with no kind read, any one on a server before 10, which has no
    // identity columns, and one whose type is not an integer, such as Oracle's NUMBER, which an identity refuses.
    static func identityKind(of column: PluginColumnDefinition, hasIdentityColumns: Bool = true) -> IdentityKind? {
        guard column.autoIncrement, hasIdentityColumns,
              identityTypeSpellings.contains((column.ddlSpelling ?? column.dataType).uppercased()) else { return nil }
        return column.identity?.kind
    }

    static func identityClause(for column: PluginColumnDefinition, hasIdentityColumns: Bool = true) -> String? {
        guard let kind = identityKind(of: column, hasIdentityColumns: hasIdentityColumns) else { return nil }
        let clause = "GENERATED \(kind.rawValue) AS IDENTITY"
        guard let options = identityOptions(column.identity) else { return clause }
        return "\(clause) (\(options))"
    }

    // MINVALUE and MAXVALUE are not carried, so the sequence takes its direction's defaults, and those refuse a START
    // below 1 going up or above -1 going down.
    static func identityOptions(_ identity: PluginIdentityOptions?) -> String? {
        guard let increment = number(identity?.increment), increment != 0 else { return nil }
        guard let seed = number(identity?.seed), increment > 0 ? seed >= 1 : seed <= -1 else {
            return "INCREMENT BY \(increment)"
        }
        return "START WITH \(seed) INCREMENT BY \(increment)"
    }

    // A sequence holds a bigint, so a number past Int64 is one PostgreSQL refuses, and an empty one was not read.
    private static func number(_ text: String?) -> Int64? {
        text.flatMap { Int64($0.trimmingCharacters(in: .whitespaces)) }
    }

    // Before the column's other changes: an identity column refuses DROP NOT NULL, SET DEFAULT and a non-integer type.
    // A new column that is still auto-increment, with no kind read, keeps the identity.
    static func identityRemoval(old: PluginColumnDefinition, new: PluginColumnDefinition) -> String? {
        guard identityKind(of: old) != nil, !new.autoIncrement else { return nil }
        return "DROP IDENTITY IF EXISTS"
    }

    // After them, since ADD GENERATED needs the column NOT NULL and without a default.
    static func identityChange(old: PluginColumnDefinition, new: PluginColumnDefinition) -> String? {
        guard let kind = identityKind(of: new) else { return nil }
        guard let oldKind = identityKind(of: old) else {
            return identityClause(for: new).map { "ADD \($0)" }
        }
        var clauses: [String] = []
        if kind != oldKind {
            clauses.append("SET GENERATED \(kind.rawValue)")
        }
        // A seed or an increment one side did not read says nothing.
        if let increment = number(new.identity?.increment), let oldIncrement = number(old.identity?.increment),
           increment != 0, increment != oldIncrement {
            clauses.append("SET INCREMENT BY \(increment)")
        }
        if let seed = number(new.identity?.seed), let oldSeed = number(old.identity?.seed), seed != oldSeed {
            clauses.append("SET START WITH \(seed)")
        }
        return clauses.isEmpty ? nil : clauses.joined(separator: " ")
    }

    // Past the largest key the table's own rows hold within the sequence's bounds and direction, never behind its last
    // value, or its START before the first call, and nothing on a table with no such key. A partitioned table's rows
    // sit in its partitions. Operators are named in pg_catalog, for a session path that lists another schema first.
    static func identityRestart(qualifiedTable: String, column: String) -> String {
        let tableLiteral = PostgreSQLObjectQueries.quoteLiteral(qualifiedTable)
        let relation = "\(tableLiteral)::pg_catalog.regclass"
        let sequence = "pg_catalog.pg_get_serial_sequence(\(tableLiteral), "
            + "\(PostgreSQLObjectQueries.quoteLiteral(column)))::pg_catalog.regclass"
        let key = "r.\(PostgreSQLObjectQueries.quoteIdentifier(column))"
        let ownRows = "(r.tableoid OPERATOR(pg_catalog.=) \(relation) OR (SELECT k.relkind FROM pg_catalog.pg_class k "
            + "WHERE k.oid OPERATOR(pg_catalog.=) \(relation)) OPERATOR(pg_catalog.=) 'p')"
        let inBounds = "\(key) OPERATOR(pg_catalog.>=) s.seqmin AND \(key) OPERATOR(pg_catalog.<=) s.seqmax"
        func edge(_ aggregate: String) -> String {
            "(SELECT pg_catalog.\(aggregate)(\(key)) FROM \(qualifiedTable) AS r WHERE \(ownRows) AND \(inBounds))"
        }
        let ascending = "s.seqincrement OPERATOR(pg_catalog.>) 0"
        return "SELECT pg_catalog.setval(s.seqrelid, "
            + "CASE WHEN \(ascending) THEN GREATEST(e.edge, e.issued) ELSE LEAST(e.edge, e.issued) END) "
            + "FROM pg_catalog.pg_sequence s CROSS JOIN LATERAL (SELECT "
            + "CASE WHEN \(ascending) THEN \(edge("max")) ELSE \(edge("min")) END AS edge, "
            + "pg_catalog.pg_sequence_last_value(s.seqrelid) AS issued) e "
            + "WHERE s.seqrelid OPERATOR(pg_catalog.=) \(sequence) AND e.edge IS NOT NULL "
            + "AND (e.issued IS NOT NULL OR CASE WHEN \(ascending) THEN e.edge OPERATOR(pg_catalog.>=) s.seqstart "
            + "ELSE e.edge OPERATOR(pg_catalog.<=) s.seqstart END)"
    }

    /// The same choice for `ALTER COLUMN ... TYPE`, which takes no serial pseudo-type: a serial column
    /// is an integer column with a sequence default, and PostgreSQL rejects `TYPE SERIAL`.
    static func alteredType(for column: PluginColumnDefinition) -> String {
        column.ddlSpelling ?? column.dataType
    }

    /// What follows `COLLATE`, or nil to write no clause.
    ///
    /// Only `ddlCollation`, never `collation`: that one is a display name with no schema, and
    /// PostgreSQL refuses both `COLLATE C` and a collation named outside its own schema. It is
    /// written while the column is still the type it was read as, where the server already took that
    /// collation, and after a retype only to one of the built-in string types, which take any
    /// collation. Anything else might not take one at all: `COLLATE` on an `integer`, a serial or an
    /// enum is refused, and a domain or an extension type is left to its own default.
    static func collation(for column: PluginColumnDefinition) -> String? {
        guard !column.autoIncrement, let collation = column.ddlCollation else { return nil }
        guard column.ddlSpelling != nil || isBuiltInStringType(column.dataType) else { return nil }
        return collation
    }

    /// The argument of `ALTER COLUMN ... TYPE`, or nil when neither the type nor the collation moved.
    ///
    /// The collation goes in every retype that keeps one, because `TYPE` without `COLLATE` resets it
    /// to the new type's default: measured on PostgreSQL 17.11, `varchar(10) COLLATE "C"` retyped to
    /// `varchar(20)` came back with the database default. A collation that changed on its own is a
    /// retype to the same type. It rebuilds the column's indexes, and like any retype it is refused
    /// on a column a view or a generated column reads.
    static func alterType(old: PluginColumnDefinition, new: PluginColumnDefinition) -> String? {
        let typeChanged = old.dataType.uppercased() != new.dataType.uppercased()
        guard typeChanged || old.ddlCollation != new.ddlCollation else { return nil }
        let type = alteredType(for: new)
        guard let collation = collation(for: new) else { return type }
        return "\(type) COLLATE \(collation)"
    }

    static func defaultExpression(for column: PluginColumnDefinition) -> String? {
        column.ddlDefault ?? column.defaultValue
    }

    static func generationExpression(for column: PluginColumnDefinition) -> String? {
        (column.ddlGenerationExpression ?? column.generationExpression)?.nilIfEmpty
    }

    private static let bigIntegerSpellings: Set<String> = ["BIGINT", "INT8"]
    private static let identityTypeSpellings: Set<String> = ["SMALLINT", "INT2", "INTEGER", "INT", "INT4", "BIGINT", "INT8"]

    /// Every spelling PostgreSQL's grammar gives `text`, `varchar` and `bpchar`, with any modifier and
    /// array bounds after it. Measured on PostgreSQL 17.11, each takes `COLLATE pg_catalog."C"`.
    private static func isBuiltInStringType(_ dataType: String) -> Bool {
        let base = dataType.prefix { $0 != "(" && $0 != "[" }
        let words = base.uppercased().split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return builtInStringTypes.contains(words)
    }

    private static let builtInStringTypes: Set<String> = [
        "TEXT", "VARCHAR", "BPCHAR",
        "CHARACTER", "CHARACTER VARYING", "CHAR", "CHAR VARYING",
        "NATIONAL CHARACTER", "NATIONAL CHARACTER VARYING", "NATIONAL CHAR", "NATIONAL CHAR VARYING",
        "NCHAR", "NCHAR VARYING"
    ]
}
