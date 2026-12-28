import Foundation
import TableProPluginKit

// The types Oracle compares with `=` and sorts. Measured on 23ai, everything else fails or matches nothing: a LOB or
// VECTOR raises ORA-22848, a LONG ORA-00997, XMLTYPE and object types ORA-00932, and a JSON column compared with its
// own text matches no row at all.
nonisolated enum OracleScalarType {
    static func contains(_ typeName: String) -> Bool {
        names.contains(baseName(typeName))
    }

    // Uppercased, every parenthesized modifier removed and spaces collapsed, so `TIMESTAMP(6) WITH TIME ZONE`,
    // `timestamp with time zone` and `TIMESTAMP WITH TIME ZONE` agree.
    static func baseName(_ typeName: String) -> String {
        var result = ""
        var depth = 0
        for character in typeName.uppercased() {
            switch character {
            case "(":
                depth += 1
            case ")":
                depth = max(depth - 1, 0)
            default:
                guard depth == 0 else { continue }
                result.append(character)
            }
        }
        return result.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    // The types whose text Oracle reads by the session's NLS settings, so a quoted value fails or means another one.
    static func isReadByNLSSettings(_ typeName: String) -> Bool {
        namesReadByNLSSettings.contains(baseName(typeName))
    }

    private static let names: Set<String> = namesReadByNLSSettings.union([
        "VARCHAR2", "VARCHAR", "NVARCHAR2", "CHAR", "NCHAR", "RAW", "ROWID", "UROWID", "BOOLEAN"
    ])

    private static let namesReadByNLSSettings: Set<String> = [
        "NUMBER", "FLOAT", "INTEGER", "INT", "SMALLINT", "DECIMAL", "DEC", "NUMERIC", "REAL", "DOUBLE PRECISION",
        "BINARY_FLOAT", "BINARY_DOUBLE", "BINARY_INTEGER", "PLS_INTEGER",
        "DATE", "TIMESTAMP", "TIMESTAMP WITH TIME ZONE", "TIMESTAMP WITH LOCAL TIME ZONE",
        "INTERVAL DAY TO SECOND", "INTERVAL YEAR TO MONTH"
    ]
}

nonisolated enum OracleColumnClass {
    // DATE holds a time of day to the second. Classified by its name it reads as a calendar date, and the grid, export,
    // copy and compare all drop the time. `TIMESTAMP(0)` has exactly its range and precision.
    static func typeName(for typeName: String) -> String? {
        OracleScalarType.baseName(typeName) == "DATE" ? "TIMESTAMP(0)" : nil
    }

    // Nil where no column needs a hint.
    static func resultMeta(columns: [String], typeNames: [String]) -> [PluginColumnInfo]? {
        guard columns.count == typeNames.count else { return nil }
        let hints = typeNames.map(typeName(for:))
        guard hints.contains(where: { $0 != nil }) else { return nil }
        return columns.indices.map { index in
            column(name: columns[index], typeName: typeNames[index], classifiedAs: hints[index])
        }
    }

    // Another schema's type or a `REF` is classified by its bare name, so CREATE TABLE needs the declared spelling.
    static func ddlSpelling(forDeclaredType declared: String) -> String? {
        let trimmed = declared.trimmingCharacters(in: .whitespaces)
        return trimmed.hasPrefix("\"") || trimmed.uppercased().hasPrefix("REF ") ? trimmed : nil
    }

    private static func column(name: String, typeName: String, classifiedAs hint: String?) -> PluginColumnInfo {
        PluginColumnInfo(
            name: name,
            dataType: typeName,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            classificationTypeName: hint
        )
    }
}
