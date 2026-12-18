import Foundation

// The types Oracle compares with `=` and sorts. Measured on 23ai, everything else fails or matches nothing: a LOB or
// VECTOR raises ORA-22848, a LONG ORA-00997, XMLTYPE and object types ORA-00932, and a JSON column compared with its
// own text matches no row at all.
public enum OracleScalarType {
    public static func contains(_ typeName: String) -> Bool {
        names.contains(baseName(typeName))
    }

    // Uppercased, every parenthesized modifier removed and spaces collapsed, so `TIMESTAMP(6) WITH TIME ZONE`,
    // `timestamp with time zone` and `TIMESTAMP WITH TIME ZONE` agree.
    public static func baseName(_ typeName: String) -> String {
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

    private static let names: Set<String> = [
        "VARCHAR2", "VARCHAR", "NVARCHAR2", "CHAR", "NCHAR",
        "NUMBER", "FLOAT", "INTEGER", "INT", "SMALLINT", "DECIMAL", "DEC", "NUMERIC", "REAL", "DOUBLE PRECISION",
        "BINARY_FLOAT", "BINARY_DOUBLE", "BINARY_INTEGER", "PLS_INTEGER",
        "DATE", "TIMESTAMP", "TIMESTAMP WITH TIME ZONE", "TIMESTAMP WITH LOCAL TIME ZONE",
        "INTERVAL DAY TO SECOND", "INTERVAL YEAR TO MONTH",
        "RAW", "ROWID", "UROWID", "BOOLEAN"
    ]
}
