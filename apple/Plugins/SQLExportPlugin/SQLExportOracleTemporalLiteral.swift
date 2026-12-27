import Foundation

// Oracle reads a quoted date through the restoring session's NLS_DATE_FORMAT, `DD-MON-RR` by default, and refuses
// `'2020-01-31 01:00:00'` with ORA-01861.
nonisolated internal enum SQLExportOracleTemporalLiteral {
    case date
    case timestamp

    internal init?(typeName: String, databaseTypeId: String) {
        guard databaseTypeId == "Oracle" else { return nil }
        let upper = typeName.uppercased()
        if upper == "DATE" {
            self = .date
        } else if upper.hasPrefix("TIMESTAMP") {
            self = .timestamp
        } else {
            return nil
        }
    }

    internal func render(_ value: String) -> String? {
        guard Self.startsWithDateAndTime(value), !value.unicodeScalars.contains(where: { "'\n\r".unicodeScalars.contains($0) }) else { return nil }
        let value = Self.signedYear(value)
        return switch self {
        case .date: "TO_DATE('\(value)', 'SYYYY-MM-DD HH24:MI:SS')"
        case .timestamp: "TIMESTAMP '\(value)'"
        }
    }

    // The driver writes a year before AD 1 as `0044-… BC`, and neither literal takes the era.
    private static func signedYear(_ value: String) -> String {
        value.hasSuffix(" BC") ? "-" + value.dropLast(3) : value
    }

    private static func startsWithDateAndTime(_ value: String) -> Bool {
        let shape = "0000-00-00 00:00:00".utf8
        let text = value.utf8.drop { $0 == UInt8(ascii: "-") }
        guard text.count >= shape.count else { return false }
        return zip(shape, text).allSatisfy { expected, byte in
            expected == UInt8(ascii: "0") ? (UInt8(ascii: "0") ... UInt8(ascii: "9")).contains(byte) : byte == expected
        }
    }
}
