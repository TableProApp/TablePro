//
//  ColumnType.swift
//  TablePro
//
//  Column type metadata for type-aware formatting, display and editing.
//  Driver-specific type mapping lives in each plugin.
//

import Foundation

// Not a Bool: a scalar element fits a one-line field, a JSON element is a document and needs the JSON viewer.
enum ArrayElementEditor: Equatable, Sendable {
    case scalar
    case json
}

enum ColumnType: Equatable, Sendable {
    case text(rawType: String?)
    case integer(rawType: String?)
    case decimal(rawType: String?)
    case date(rawType: String?)
    case timestamp(rawType: String?)
    case datetime(rawType: String?)
    case boolean(rawType: String?)
    case blob(rawType: String?)
    case json(rawType: String?)
    case enumType(rawType: String?, values: [String]?)
    case set(rawType: String?, values: [String]?)
    case spatial(rawType: String?)
    case vector(rawType: String?)
    indirect case array(rawType: String?, element: ColumnType)

    var rawType: String? {
        switch self {
        case .text(let raw), .integer(let raw), .decimal(let raw),
             .date(let raw), .timestamp(let raw), .datetime(let raw),
             .boolean(let raw), .blob(let raw), .json(let raw),
             .spatial(let raw), .vector(let raw), .array(let raw, _):
            return raw
        case .enumType(let raw, _), .set(let raw, _):
            return raw
        }
    }

    // MARK: - Display Properties

    var displayName: String {
        switch self {
        case .text: return "Text"
        case .integer: return "Integer"
        case .decimal: return "Decimal"
        case .date: return "Date"
        case .timestamp: return "Timestamp"
        case .datetime: return "DateTime"
        case .boolean: return "Boolean"
        case .blob: return "Binary"
        case .json: return "JSON"
        case .enumType: return "Enum"
        case .set: return "Set"
        case .spatial: return "Spatial"
        case .vector: return "Vector"
        case .array(_, let element): return "\(element.displayName) Array"
        }
    }

    var isJsonType: Bool {
        switch self {
        case .json:
            return true
        default:
            return false
        }
    }

    var isDateType: Bool {
        switch self {
        case .date, .timestamp, .datetime:
            return true
        default:
            return false
        }
    }

    var isTimeOnly: Bool {
        guard isDateType, let raw = rawType?.uppercased() else { return false }
        let base = raw.prefix { $0 != "(" }.trimmingCharacters(in: .whitespaces)
        return base == "TIME"
            || base == "TIMETZ"
            || base == "TIME WITHOUT TIME ZONE"
            || base == "TIME WITH TIME ZONE"
    }

    // A value of this type names an instant, so text written for it carries the offset it was picked in.
    var storesTimeZone: Bool {
        guard isDateType, let raw = rawType?.uppercased() else { return false }
        let base = raw.prefix { $0 != "(" }.trimmingCharacters(in: .whitespaces)
        return base == "TIMESTAMPTZ" || base == "TIMETZ" || base == "DATETIMEOFFSET"
            || base.hasSuffix(" WITH TIME ZONE") || raw.hasSuffix(" WITH TIME ZONE")
    }

    var isLongText: Bool {
        guard let raw = rawType?.uppercased() else {
            return false
        }

        // MySQL long text types (exact match to avoid matching VARCHAR, etc.)
        if raw == "TEXT" || raw == "TINYTEXT" || raw == "MEDIUMTEXT" || raw == "LONGTEXT" {
            return true
        }

        // PostgreSQL/SQLite CLOB type, MSSQL NTEXT type
        if raw == "CLOB" || raw == "NTEXT" {
            return true
        }

        return false
    }

    // Kept out of browse queries: MEDIUMTEXT runs to 16MB and LONGTEXT to 4GB, where TEXT stops at 65KB.
    var isVeryLongText: Bool {
        guard let raw = rawType?.uppercased() else { return false }
        return raw == "MEDIUMTEXT" || raw == "LONGTEXT" || raw == "CLOB"
    }

    var isEnumType: Bool {
        switch self {
        case .enumType:
            return true
        default:
            return false
        }
    }

    var isSetType: Bool {
        switch self {
        case .set:
            return true
        default:
            return false
        }
    }

    // True from the result set alone, before the allowed values arrive on the metadata round trip.
    var isEnumOrSetType: Bool {
        isEnumType || isSetType
    }

    var isBooleanType: Bool {
        switch self {
        case .boolean: return true
        default: return false
        }
    }

    var isBlobType: Bool {
        switch self {
        case .blob: return true
        default: return false
        }
    }

    // Sent '', non-strict MySQL stores a zero value, SQL Server 1900-01-01 or 0, SQLite keeps the text, and strict engines refuse it.
    var hasEmptyValue: Bool {
        switch self {
        case .text(let rawType):
            return Self.isCharacterText(rawType)
        case .set, .blob:
            return true
        case .enumType(_, let values):
            return values?.contains("") ?? false
        case .date, .timestamp, .datetime, .integer, .decimal, .boolean, .json, .spatial, .vector, .array:
            return false
        }
    }

    // Servers refuse the letters NULL in a typed column, coerce them or keep them as text, so typed there they mean NULL.
    func readsAsNull(_ text: String) -> Bool {
        guard !text.isEmpty else { return !hasEmptyValue }
        let word = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard word.caseInsensitiveCompare("NULL") == .orderedSame else { return false }
        return !holdsNullWord(text)
    }

    private func holdsNullWord(_ text: String) -> Bool {
        switch self {
        case .text(let rawType):
            return Self.isCharacterText(rawType)
        case .blob:
            return true
        // Labels not loaded yet cannot show that one spells NULL.
        case .enumType(_, let values), .set(_, let values):
            return values?.contains { $0 == text || $0.caseInsensitiveCompare("NULL") == .orderedSame } ?? false
        // JSON's own `null` is a value, apart from SQL NULL; no other spelling parses as JSON.
        case .json:
            return text.trimmingCharacters(in: .whitespacesAndNewlines) == "null"
        case .date, .timestamp, .datetime, .integer, .decimal, .boolean, .spatial, .vector, .array:
            return false
        }
    }

    private static func isCharacterText(_ rawType: String?) -> Bool {
        !nonCharacterTextTypes.contains(baseTypeName(rawType))
    }

    // Filed under .text by the classifier, by name or as the fallback, yet none of them holds an empty string.
    private static let nonCharacterTextTypes: Set<String> = [
        "YEAR", "UUID", "TIMEUUID", "UNIQUEIDENTIFIER",
        "INET", "CIDR", "MACADDR", "MACADDR8", "IPV4", "IPV6", "INTERVAL"
    ]

    // Cassandra's `timeuuid` counts, though it takes version 1 only.
    var isUUIDType: Bool {
        guard case .text(let rawType) = self else { return false }
        return Self.uuidTypeNames.contains(Self.baseTypeName(rawType))
    }

    var isTimeUUIDType: Bool {
        guard case .text(let rawType) = self else { return false }
        return Self.baseTypeName(rawType) == "TIMEUUID"
    }

    private static let uuidTypeNames: Set<String> = ["UUID", "UNIQUEIDENTIFIER", "TIMEUUID"]

    // `Nullable(UUID)`, `year(4)` and `INTERVAL DAY TO SECOND` all name their type in the first word.
    private static func baseTypeName(_ rawType: String?) -> String {
        guard var name = rawType?.uppercased() else { return "" }
        while let wrapper = typeWrappers.first(where: { name.hasPrefix($0) }) {
            name.removeFirst(wrapper.count)
        }
        return String(name.prefix { $0.isLetter || $0.isNumber || $0 == "_" })
    }

    // ClickHouse's `Nullable(String)` and `LowCardinality(Nullable(String))` are the type they wrap.
    static func unwrappedTypeName(_ rawType: String?) -> String? {
        guard var name = rawType?.trimmingCharacters(in: .whitespaces) else { return nil }
        while name.hasSuffix(")"), let wrapper = typeWrappers.first(where: { name.uppercased().hasPrefix($0) }) {
            name = String(name.dropFirst(wrapper.count).dropLast()).trimmingCharacters(in: .whitespaces)
        }
        return name
    }

    private static let typeWrappers = ["NULLABLE(", "LOWCARDINALITY("]

    var arrayElement: ColumnType? {
        switch self {
        case .array(_, let element): return element
        default: return nil
        }
    }

    // JSON elements qualify because PostgreSQL's array quoting round-trips a `jsonb[]` literal byte for byte, NULLs included.
    var arrayElementEditor: ArrayElementEditor? {
        guard let element = arrayElement else { return nil }
        switch element {
        case .text, .integer, .decimal, .date, .timestamp, .datetime, .boolean, .enumType, .set:
            return .scalar
        case .json:
            return .json
        case .blob, .spatial, .vector, .array:
            return nil
        }
    }

    var supportsElementEditing: Bool { arrayElementEditor != nil }

    var isVectorType: Bool {
        if case .vector = self { return true }
        return false
    }

    // Only a lone number is a dimension count: Oracle spells `VECTOR(3, FLOAT32)` and Snowflake `VECTOR(FLOAT, 256)`.
    var vectorDimensions: Int? {
        guard case .vector(let rawType?) = self,
              let open = rawType.firstIndex(of: "("),
              let close = rawType[open...].firstIndex(of: ")") else { return nil }
        let modifier = rawType[rawType.index(after: open)..<close].trimmingCharacters(in: .whitespaces)
        guard let dimensions = Int(modifier), dimensions > 0 else { return nil }
        return dimensions
    }

    // The type as the server names it, which the inspector and the value popovers show; the generic word only where
    // the driver reports none (Redis marks its own kinds).
    var serverName: String {
        guard let raw = rawType, !raw.isEmpty, !raw.hasPrefix("Redis") else { return badgeLabel }
        return raw
    }

    var badgeLabel: String {
        switch self {
        case .boolean: return "bool"
        case .json: return "json"
        case .date, .timestamp, .datetime: return "date"
        case .enumType(let rawType, _):
            return rawType == "RedisType" ? "option" : "enum"
        case .set: return "set"
        case .integer(let rawType):
            return rawType == "RedisInt" ? "second" : "number"
        case .decimal: return "number"
        case .blob: return "binary"
        case .text(let rawType):
            return rawType == "RedisRaw" ? "raw" : "string"
        case .spatial: return "spatial"
        case .vector: return "vector"
        case .array(_, let element): return "\(element.badgeLabel)[]"
        }
    }

    // Reaches into arrays: setting the labels on the scalar cases alone left an `ENUM[]` element editor offering free text.
    func withAllowedValues(_ values: [String]) -> ColumnType {
        switch self {
        case .enumType(let rawType, _):
            return .enumType(rawType: rawType, values: values)
        case .set(let rawType, _):
            return .set(rawType: rawType, values: values)
        case .array(let rawType, let element):
            return .array(rawType: rawType, element: element.withAllowedValues(values))
        case .text, .integer, .decimal, .date, .timestamp, .datetime, .boolean, .blob, .json, .spatial, .vector:
            return self
        }
    }

    var enumValues: [String]? {
        switch self {
        case .enumType(_, let values), .set(_, let values):
            return values
        case .array(_, let element):
            return element.enumValues
        default:
            return nil
        }
    }
}
