import Foundation
import TableProCoreTypes
import TableProModels
import TableProPluginKit
import TableProSQLGrammar
import TableProSQLQuoting

// Unknown types fall to `.text`: `int_col = '5'` still matches everywhere, `text_col = 02134` finds the wrong row.
nonisolated public enum FilterColumnKind {
    // A nil engine keeps the table every engine shares.
    public static func kind(forTypeName typeName: String, databaseType: DatabaseType? = nil) -> PluginColumnKind {
        let base = typeName.lowercased().prefix { $0 != "(" }
        let words = base.split(whereSeparator: \.isWhitespace).filter { $0 != "unsigned" }
        // PostgreSQL's `bit varying` is a bit string, and `= 101` has no operator there.
        guard let first = words.first.map(String.init), !words.contains("varying") else { return .text }
        let kind: PluginColumnKind
        if integerNames.contains(first) {
            kind = .integer
        } else if decimalNames.contains(first) {
            kind = .decimal
        } else {
            return .text
        }
        return engineKind(kind, typeName: first, databaseType: databaseType)
    }

    public static func column(named name: String, in columns: [ColumnInfo]) -> ColumnInfo? {
        if let exact = columns.first(where: { $0.name == name }) { return exact }
        let folded = columns.filter { $0.name.caseInsensitiveCompare(name) == .orderedSame }
        return folded.count == 1 ? folded.first : nil
    }

    // A SQLite column with no affinity (typeless, any BLOB, ANY in a STRICT table) does not match a
    // stored 5 to `= '5'`: keep the untyped rule there.
    public static func kind(of column: ColumnInfo?, databaseType: DatabaseType? = nil) -> PluginColumnKind? {
        guard let column else { return nil }
        let typeName = column.typeName.trimmingCharacters(in: .whitespaces).lowercased()
        guard !typeName.isEmpty, !typeName.contains("blob"), typeName != "any" else { return nil }
        return kind(forTypeName: typeName, databaseType: databaseType)
    }

    // An unread column counts as not character data, since a text cast is valid on every column.
    public static func isCharacterType(_ column: ColumnInfo?) -> Bool {
        guard let column else { return false }
        let base = column.typeName.lowercased().prefix { $0 != "(" }.trimmingCharacters(in: .whitespaces)
        return base.contains("char") || base.hasSuffix("text") || characterNames.contains(base)
    }

    // SQLite keeps 5 and '5' apart in a column with no affinity, and the text the grid read cannot say which one it was.
    // Every engine that runs SQLite stores values the same way.
    public static func comparesEitherStorageClass(_ column: ColumnInfo?, databaseType: DatabaseType?) -> Bool {
        databaseType?.isSQLiteFamily == true && kind(of: column, databaseType: databaseType) == nil
    }

    // The catalog's own type answers: MariaDB lists a JSON column as `longtext` and compares it as text.
    public static func comparesJSONByValue(_ column: ColumnInfo?, databaseType: DatabaseType?) -> Bool {
        guard let column, let databaseType, mysqlServers.contains(databaseType) else { return false }
        return column.typeName.trimmingCharacters(in: .whitespaces).lowercased() == "json"
    }

    public static func comparesAsMySQLFloat(_ column: ColumnInfo?, databaseType: DatabaseType?) -> Bool {
        guard let column, let databaseType, mysqlServers.contains(databaseType) else { return false }
        return MySQLFloatColumn.isFloat(typeName: column.typeName)
    }

    // The columns the server sends cut to six digits, so a read adds each one's whole value.
    public static func cutFloatNames(_ columns: [ColumnInfo], databaseType: DatabaseType) -> [String] {
        guard mysqlServers.contains(databaseType) else { return [] }
        return columns.filter { MySQLFloatColumn.isCut(typeName: $0.typeName) && !$0.isReadOnlyByStar }.map(\.name)
    }

    // Without the products that only speak MySQL's protocol and may compare or print a value their own way.
    private static let mysqlServers: Set<DatabaseType> = [.mysql, .mariadb, .tidb]

    // Character.isNumber takes digits of every script, and no engine parses those as a number.
    // An integer column takes a fraction bare too: PostgreSQL and SQL Server reject `int_col > '5.5'`.
    public static func isBareNumber(_ value: String, kind: PluginColumnKind?) -> Bool {
        guard value.unicodeScalars.allSatisfy(\.isASCII) else { return false }
        return kind != .text && PluginNumericLiteral.isValid(value)
    }

    // The literal that identifies a row by one key value. Off SQLite a column the caller could not read stays quoted,
    // which every typed column accepts except MySQL BIT. A `.numberOrText` caller also holds the row to SQLite's own
    // text for it, since another spelling of the same REAL parses to the same number.
    public static func keyLiteral(_ value: String, column: ColumnInfo?, databaseType: DatabaseType) -> ComparisonLiteral {
        if comparesEitherStorageClass(column, databaseType: databaseType) {
            return SQLiteNumberText.isStoredSpelling(value) ? .numberOrText(value) : .text(value)
        }
        if let column, comparesAsMySQLFloat(column, databaseType: databaseType),
           let stored = MySQLFloatColumn.shownValue(value, typeName: column.typeName) {
            return .number(stored)
        }
        guard let kind = kind(of: column, databaseType: databaseType) else { return .text(value) }
        return isBareNumber(value, kind: kind) ? .number(value) : .text(value)
    }

    // PostgreSQL resolves a quoted literal to the column's own type, so only an integer column needs a bare
    // number: `bit = 101` and `boolean = 1` have no operator, and a `real` never equals the numeric 0.1.
    // DuckDB runs `bit = 101` and finds no row; `bit = '101'` finds it.
    private static func engineKind(_ kind: PluginColumnKind, typeName: String, databaseType: DatabaseType?) -> PluginColumnKind {
        switch databaseType {
        case .postgresql?, .redshift?:
            return kind == .integer && !nonNumericIntegerNames.contains(typeName) ? .integer : .text
        case .duckdb?:
            return typeName == "bit" ? .text : kind
        default:
            return kind
        }
    }

    private static let characterNames: Set<String> = ["string", "clob", "nclob", "name", "citext"]

    private static let nonNumericIntegerNames: Set<String> = ["bit", "bool", "boolean"]

    private static let integerNames: Set<String> = [
        "int", "integer", "tinyint", "smallint", "mediumint", "bigint",
        "int1", "int2", "int3", "int4", "int8",
        "serial", "smallserial", "bigserial",
        "hugeint", "uhugeint", "utinyint", "usmallint", "uinteger", "ubigint",
        "bit", "bool", "boolean"
    ]

    private static let decimalNames: Set<String> = [
        "decimal", "numeric", "number", "real", "float", "double",
        "float4", "float8", "binary_float", "binary_double"
    ]
}

nonisolated public enum ComparisonLiteral: Equatable, Sendable {
    case number(String)
    case text(String)
    case numberOrText(String)
}
