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
        let spelling = declared.uppercased()
        return bigIntegerSpellings.contains(spelling) || isNumeric(spelling) ? "BIGSERIAL" : "SERIAL"
    }

    // A sequence counts in bigint, so a NUMERIC key, such as one from Oracle's NUMBER, keeps that range.
    private static func isNumeric(_ spelling: String) -> Bool {
        ["NUMERIC", "DECIMAL", "NUMBER"].contains { spelling == $0 || spelling.hasPrefix($0 + "(") }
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
    static func identityChange(
        old: PluginColumnDefinition,
        new: PluginColumnDefinition,
        hasIdentityColumns: Bool = true
    ) -> String? {
        guard let kind = identityKind(of: new, hasIdentityColumns: hasIdentityColumns) else { return nil }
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

    // Past the largest key the table's own rows hold within the sequence's bounds and direction, and only when the next
    // value would reach it, so a pending RESTART or a sequence already further keeps its place. A cycling sequence wraps
    // past any key and is left alone. A partitioned table's rows sit in its partitions; an inheritance child's are its
    // own. The names resolve on the session's path, and the rest runs on pg_catalog alone. The identity's sequence comes
    // before a serial's the column still owns, which `pg_get_serial_sequence` can answer with instead.
    static func identityRestart(qualifiedTable: String, column: String) -> String {
        let tableLiteral = PostgreSQLObjectQueries.quoteLiteral(qualifiedTable)
        let columnLiteral = PostgreSQLObjectQueries.quoteLiteral(column)
        let body = [
            "DECLARE",
            "  tp_saved pg_catalog.text := pg_catalog.current_setting('search_path');",
            "  tp_table pg_catalog.oid := \(tableLiteral)::pg_catalog.regclass;",
            "  tp_seq pg_catalog.regclass;",
            "  tp_kind pg_catalog.\"char\";",
            "  tp_increment pg_catalog.numeric;",
            "  tp_min pg_catalog.numeric;",
            "  tp_max pg_catalog.numeric;",
            "  tp_cycles pg_catalog.bool;",
            "  tp_last pg_catalog.numeric;",
            "  tp_called pg_catalog.bool;",
            "  tp_key pg_catalog.numeric;",
            "  tp_rls pg_catalog.text := pg_catalog.current_setting('row_security');",
            "BEGIN",
            "  PERFORM pg_catalog.set_config('search_path', 'pg_catalog', true);",
            // A policy that would hide keys from the owner fails the read instead of seeding below them.
            "  PERFORM pg_catalog.set_config('row_security', 'off', true);",
            ownedSequenceLookup(column: columnLiteral, kinds: "'i', 'a'", into: "tp_seq"),
            "  IF tp_seq IS NOT NULL THEN",
            "    SELECT relkind INTO tp_kind FROM pg_class WHERE oid = tp_table;",
            "    IF pg_catalog.current_setting('server_version_num')::int >= 100000 THEN",
            "      EXECUTE 'SELECT seqincrement, seqmin, seqmax, seqcycle FROM pg_sequence WHERE seqrelid = $1'",
            "        INTO tp_increment, tp_min, tp_max, tp_cycles USING tp_seq;",
            "    ELSE",
            "      EXECUTE pg_catalog.format('SELECT increment_by, min_value, max_value, is_cycled FROM %s', tp_seq)",
            "        INTO tp_increment, tp_min, tp_max, tp_cycles;",
            "    END IF;",
            "    IF NOT tp_cycles THEN",
            "      EXECUTE pg_catalog.format('SELECT last_value, is_called FROM %s', tp_seq) INTO tp_last, tp_called;",
            "      EXECUTE pg_catalog.format('SELECT %s(%I)::numeric FROM %s%s WHERE %I BETWEEN $1 AND $2',",
            "          CASE WHEN tp_increment > 0 THEN 'max' ELSE 'min' END, \(columnLiteral),",
            "          CASE WHEN tp_kind = 'p' THEN '' ELSE 'ONLY ' END, tp_table::regclass, \(columnLiteral))",
            "        INTO tp_key USING tp_min::pg_catalog.int8, tp_max::pg_catalog.int8;",
            "      IF tp_called THEN",
            "        tp_last := tp_last + tp_increment;",
            "      END IF;",
            "      IF tp_key IS NOT NULL",
            "          AND ((tp_increment > 0 AND tp_key >= tp_last) OR (tp_increment < 0 AND tp_key <= tp_last)) THEN",
            "        PERFORM pg_catalog.setval(tp_seq, tp_key::bigint, true);",
            "      END IF;",
            "    END IF;",
            "  END IF;",
            "  PERFORM pg_catalog.set_config('row_security', tp_rls, true);",
            "  PERFORM pg_catalog.set_config('search_path', tp_saved, true);",
            "END"
        ].joined(separator: "\n")
        return doBlock(body)
    }

    /// The sequence name a `nextval('name'::regclass)` default reads, as the server printed it, or nil when the
    /// expression names none in a literal.
    static func nextvalSequenceName(_ expression: String) -> String? {
        guard let call = expression.range(of: "nextval(", options: .caseInsensitive) else { return nil }
        var index = call.upperBound
        while index < expression.endIndex, expression[index] == "(" || expression[index].isWhitespace {
            index = expression.index(after: index)
        }
        guard index < expression.endIndex, expression[index] == "'" else { return nil }
        index = expression.index(after: index)
        var name = ""
        while index < expression.endIndex {
            let character = expression[index]
            index = expression.index(after: index)
            guard character == "'" else {
                name.append(character)
                continue
            }
            guard index < expression.endIndex, expression[index] == "'" else { return name.isEmpty ? nil : name }
            name.append("'")
            index = expression.index(after: index)
        }
        return nil
    }

    // After ADD GENERATED over a serial: the sequence the column still owns would outlive it unused, so it is dropped,
    // or only disowned while a default or a view still reads it. Only the sequence the old default read is touched: a
    // column can own one sequence while its default reads another. `readSequence` resolves on the session's path, the
    // one the default was read on, and a name that no longer resolves leaves the sequence where it is.
    static func serialSequenceRelease(qualifiedTable: String, column: String, readSequence: String) -> String {
        let tableLiteral = PostgreSQLObjectQueries.quoteLiteral(qualifiedTable)
        let columnLiteral = PostgreSQLObjectQueries.quoteLiteral(column)
        let readLiteral = PostgreSQLObjectQueries.quoteLiteral(readSequence)
        let body = [
            "DECLARE",
            "  tp_saved pg_catalog.text := pg_catalog.current_setting('search_path');",
            "  tp_table pg_catalog.oid := \(tableLiteral)::pg_catalog.regclass;",
            "  tp_read pg_catalog.regclass := pg_catalog.to_regclass(\(readLiteral));",
            "  tp_seq pg_catalog.regclass;",
            "BEGIN",
            "  PERFORM pg_catalog.set_config('search_path', 'pg_catalog', true);",
            ownedSequenceLookup(column: columnLiteral, kinds: "'a'", into: "tp_seq"),
            "  IF tp_seq IS NOT NULL AND tp_seq = tp_read THEN",
            "    IF EXISTS (SELECT 1 FROM pg_depend WHERE refclassid = 'pg_class'::regclass AND refobjid = tp_seq",
            "        AND deptype = 'n') THEN",
            "      EXECUTE pg_catalog.format('ALTER SEQUENCE %s OWNED BY NONE', tp_seq);",
            "    ELSE",
            "      EXECUTE pg_catalog.format('DROP SEQUENCE %s', tp_seq);",
            "    END IF;",
            "  END IF;",
            "  PERFORM pg_catalog.set_config('search_path', tp_saved, true);",
            "END"
        ].joined(separator: "\n")
        return doBlock(body)
    }

    // The sequence `tp_table`'s column depends on as its identity ('i') or its owned serial ('a'), the first of `kinds`.
    private static func ownedSequenceLookup(column: String, kinds: String, into variable: String) -> String {
        [
            "  SELECT d.objid::regclass INTO \(variable) FROM pg_depend d",
            "    JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid",
            "    JOIN pg_class s ON s.oid = d.objid",
            "    WHERE d.classid = 'pg_class'::regclass AND d.refclassid = 'pg_class'::regclass",
            "      AND d.refobjid = tp_table AND a.attname = \(column) AND s.relkind = 'S' AND d.deptype IN (\(kinds))",
            "    ORDER BY d.deptype = 'i' DESC LIMIT 1;",
        ].joined(separator: "\n")
    }

    private static func doBlock(_ body: String) -> String {
        var tag = "$tablepro$"
        var attempt = 0
        while body.contains(tag) {
            attempt += 1
            tag = "$tablepro\(attempt)$"
        }
        return "DO \(tag)\n\(body)\n\(tag)"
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
