import Foundation

// The text the core gives an Oracle date, for SQL that has to match it or read it back. Oracle itself writes and reads
// one through the session's NLS settings, `DD-MON-RR` by default.
public enum OracleTemporalText {
    private static let toTheSecond = "YYYY-MM-DD HH24:MI:SS"

    // Nil for a type that holds no date.
    public static func expression(_ column: String, typeName: String) -> String? {
        let type = declared(typeName)
        // `FF` alone writes as many digits as the column declares.
        let format = type.digits == 0 ? toTheSecond : "\(toTheSecond).FF"
        switch type.name {
        case "DATE":
            return "TO_CHAR(\(column), '\(toTheSecond)')"
        case "TIMESTAMP":
            return "TO_CHAR(\(column), '\(format)')"
        case "TIMESTAMP WITH LOCAL TIME ZONE":
            let zoned = "CAST(\(column) AS TIMESTAMP(\(type.digits ?? 6)) WITH TIME ZONE)"
            return "TO_CHAR(\(zoned), '\(format)TZH:TZM')"
        case "TIMESTAMP WITH TIME ZONE":
            // A value stored in a region shows its name, and a fraction of 0, 3, 6 or 9 digits.
            let inRegion = "REGEXP_REPLACE(TO_CHAR(\(column), '\(toTheSecond).FF9'), '([.]0{9}|(000){1,2})$')"
                + " || TO_CHAR(\(column), ' TZR')"
            return "CASE WHEN TO_CHAR(\(column), 'TZR') LIKE '%:%'"
                + " THEN TO_CHAR(\(column), '\(format)TZH:TZM') ELSE \(inRegion) END"
        default:
            return nil
        }
    }

    // `TO_CHAR` writes a region in capitals, `EUROPE/PARIS`, and the grid shows `Europe/Paris`. So a pattern on this text
    // ignores case, also when the filter asks to match it.
    public static func ignoresCase(typeName: String) -> Bool {
        declared(typeName).name == "TIMESTAMP WITH TIME ZONE"
    }

    // `2024-01-02 03:04:05.500+07:00`, or `2024-10-27 02:30:00 Europe/Paris CET` with the name of the time in use where a
    // clock put back shows the hour twice. Nil for any other text.
    public static func zonedLiteral(_ text: String) -> String? {
        guard let moment = zoned(text) else { return nil }
        switch moment.zone {
        case .offset(let offset):
            return "TIMESTAMP '\(moment.local) \(offset)'"
        case .region(let region):
            return "TO_TIMESTAMP_TZ('\(moment.local) \(region)', 'SYYYY-MM-DD HH24:MI:SS.FF TZR TZD')"
        }
    }

    public static func namesRegion(_ text: String) -> Bool {
        guard case .region? = zoned(text)?.zone else { return false }
        return true
    }

    private enum Zone {
        case offset(Substring)
        case region(Substring)
    }

    private static let erasAndHalves: Set<Substring> = ["AD", "BC", "AM", "PM"]

    private static func zoned(_ text: String) -> (local: String, zone: Zone)? {
        let shape = #/(\d{4}-\d\d-\d\d)[ T](\d\d:\d\d:\d\d(?:\.\d{1,9})?)(?: ?([+\-]\d\d:\d\d)| ([A-Za-z][\w+\-\/]*(?: [A-Za-z]+)?))/#
        guard text.utf8.allSatisfy({ $0 < 0x80 }), let match = text.wholeMatch(of: shape) else { return nil }
        let local = "\(match.1) \(match.2)"
        if let offset = match.3 { return (local, .offset(offset)) }
        guard let region = match.4, !erasAndHalves.contains(region) else { return nil }
        return (local, .region(region))
    }

    // `TIMESTAMP(6) WITH TIME ZONE` as its name and 6.
    private static func declared(_ typeName: String) -> (name: String, digits: Int?) {
        let upper = typeName.uppercased()
        let parts = upper.split(separator: "(", maxSplits: 1)
        let rest = parts.count == 2 ? parts[1].split(separator: ")", maxSplits: 1, omittingEmptySubsequences: false) : []
        let words = [parts.first, rest.dropFirst().first].compactMap { $0 }
            .flatMap { $0.split(whereSeparator: \.isWhitespace) }
        return (words.joined(separator: " "), rest.first.flatMap { Int($0.filter { !$0.isWhitespace }) })
    }
}
