import Foundation

// A bound value is declared NVARCHAR(MAX) or VARBINARY(MAX), and SQL Server takes no max type into a sql_variant
// (Msg 206), so it goes in through the longest type a variant holds. That cast cuts a longer value without an error
// (measured on SQL Server 2022), so a longer one gets no placeholder.
public enum MSSQLVariantValue {
    public static let maxCharacters = 4_000
    public static let maxBytes = 8_000

    public static func isVariant(typeName: String) -> Bool {
        typeName.lowercased().prefix { $0 != "(" }.trimmingCharacters(in: .whitespaces) == "sql_variant"
    }

    // `length` counts UTF-16 code units for text, bytes for binary.
    public static func placeholder(isBinary: Bool, length: Int) -> String? {
        if isBinary {
            return length <= maxBytes ? "CAST(CAST(? AS VARBINARY(\(maxBytes))) AS SQL_VARIANT)" : nil
        }
        return length <= maxCharacters ? "CAST(CAST(? AS NVARCHAR(\(maxCharacters))) AS SQL_VARIANT)" : nil
    }
}
