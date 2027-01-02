import Foundation

// A number a driver could only read rounded arrives with a `≈` before it, as from Cloudflare D1 past 2^53. Two rows can
// round to the same number, so such a key names neither.
nonisolated enum RoundedNumberText {
    private static let firstRounded = 9_007_199_254_740_992.0

    // A text column holds no numbers, so there the same characters are the text someone stored.
    static func isRounded(_ value: String, columnType: String?) -> Bool {
        guard value.hasPrefix("≈"), !isText(columnType) else { return false }
        let number = value.dropFirst()
        guard number.allSatisfy({ "0123456789.e+-".contains($0) }), let parsed = Double(number) else { return false }
        return parsed.magnitude >= firstRounded
    }

    static func refusal(column: String) -> String {
        String(
            format: String(localized: "The number in %@ was rounded on its way from the database, so the change was not saved."),
            column
        )
    }

    private static func isText(_ columnType: String?) -> Bool {
        guard let type = columnType?.uppercased(), !type.contains("INT") else { return false }
        return ["CHAR", "CLOB", "TEXT"].contains { type.contains($0) }
    }
}
