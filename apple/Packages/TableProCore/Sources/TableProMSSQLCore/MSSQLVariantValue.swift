import Foundation

// SQL Server takes no max type into a sql_variant (Msg 206), and a bound value is declared NVARCHAR(MAX) or
// VARBINARY(MAX). So a value goes in through the longest type a variant holds. A cast to that type cuts a longer value
// without an error (measured on SQL Server 2022), so a value no type holds is refused instead.
public enum MSSQLVariantValue {
    public static let maxCharacters = 4_000
    public static let maxBytes = 8_000

    public static func isVariant(typeName: String) -> Bool {
        typeName.lowercased().prefix { $0 != "(" }.trimmingCharacters(in: .whitespaces) == "sql_variant"
    }

    // The type `value` goes in as, or nil when none holds it whole. A varchar holds twice the characters an nvarchar
    // does, and ASCII is the text every code page has.
    static func storage(of value: MSSQLParameter) -> String? {
        switch value {
        case .null:
            return "NVARCHAR(\(maxCharacters))"
        case .text(let text):
            let units = text.utf16.count
            if units <= maxCharacters { return "NVARCHAR(\(maxCharacters))" }
            return units <= maxBytes && isASCII(text) ? "VARCHAR(\(maxBytes))" : nil
        case .bytes(let data):
            return data.count <= maxBytes ? "VARBINARY(\(maxBytes))" : nil
        }
    }

    public static func placeholder(for value: MSSQLParameter) -> String? {
        storage(of: value).map { "CAST(CAST(? AS \($0)) AS SQL_VARIANT)" }
    }

    // What a parameter declared SQL_VARIANT is assigned. A plain literal is a varchar.
    static func literal(for value: MSSQLParameter) -> String? {
        guard storage(of: value) != nil else { return nil }
        if case .text(let text) = value, text.utf16.count > maxCharacters {
            return "'\(MSSQLStringLiteral.escaped(text))'"
        }
        return MSSQLParameterBatch.literal(for: value)
    }

    private static func isASCII(_ text: String) -> Bool {
        text.utf8.allSatisfy { $0 < 0x80 }
    }
}

public struct MSSQLVariantTooLongError: LocalizedError, Equatable {
    public var errorDescription: String? {
        String(localized: "A sql_variant holds at most 4,000 characters or 8,000 bytes.")
    }
}
