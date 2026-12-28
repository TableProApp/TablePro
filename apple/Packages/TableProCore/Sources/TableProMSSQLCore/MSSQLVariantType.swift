import Foundation

// The base type one sql_variant value holds, as `SQL_VARIANT_PROPERTY` describes it. The value reads as text alone, and
// text alone restores as nvarchar.
public struct MSSQLVariantType: Equatable, Sendable {
    let name: String
    let precision: Int
    let scale: Int
    // In bytes, so an nvarchar(50) reads 100.
    let byteLength: Int
    let collation: String?

    // One text holding the five properties, NULL for a NULL variant. It is a sql_variant itself, so a masking rule that
    // hides columns by type hides it only with the value it describes. The collation is always there: a database with
    // another default would store a varchar in its own code page, `?` for each character that page lacks.
    public static func propertiesExpression(ofColumn quotedColumn: String) -> String {
        func property(_ name: String) -> String {
            "CAST(SQL_VARIANT_PROPERTY(\(quotedColumn), '\(name)') AS NVARCHAR(128))"
        }
        let numbers = ["Precision", "Scale", "MaxLength"].map { "ISNULL(\(property($0)), N'0')" }
        let properties = [property("BaseType")] + numbers + ["ISNULL(\(property("Collation")), N'')"]
        return "CAST(\(properties.joined(separator: " + N'|' + ")) AS SQL_VARIANT)"
    }

    // The same description, for a value the client reads as `type` from `bytes`, db-lib's own form of it. Nil for text and
    // bytes: db-lib reports char, varchar, nchar and nvarchar as one type and names no collation, so a guess could store
    // `?` for a character the code page lacks. Without a type they are written as nvarchar and varbinary.
    public static func properties(of type: MSSQLColumnType, isNumeric: Bool, bytes: UnsafeRawBufferPointer) -> String? {
        switch type {
        case .tinyInt, .smallInt, .int, .bigInt, .bit, .float, .real, .money, .smallMoney, .dateTime, .smallDateTime,
             .date, .uniqueIdentifier:
            return "\(type.canonicalName)|0|0|\(bytes.count)|"
        case .decimal:
            // A DBNUMERIC opens with its precision and scale.
            guard bytes.count >= 2 else { return nil }
            return "\(isNumeric ? "numeric" : "decimal")|\(bytes[0])|\(bytes[1])|0|"
        case .time, .dateTime2, .dateTimeOffset:
            // A DBDATETIMEALL holds its scale in the low bits after the time, the date and the offset.
            guard bytes.count > dateTimeScaleOffset else { return nil }
            return "\(type.canonicalName)|0|\(bytes[dateTimeScaleOffset] & 0x07)|0|"
        case .char, .varchar, .text, .nchar, .nvarchar, .ntext, .binary, .varbinary, .image, .dateTimeN, .xml, .sqlVariant,
             .unknown:
            return nil
        }
    }

    private static let dateTimeScaleOffset = 14

    // The SQL text that stores `text` in a sql_variant column as the type `properties` describes. One VALUES list takes
    // one type, so the value is a sql_variant before it reaches the list.
    public static func storing(_ text: String, properties: String) -> String? {
        MSSQLVariantType(properties: properties)?.literal(for: text).map { "CAST(\($0) AS SQL_VARIANT)" }
    }

    public static func storing(_ bytes: Data, properties: String) -> String? {
        MSSQLVariantType(properties: properties)?
            .literal(forBytes: MSSQLParameterBatch.hexLiteral(bytes), count: bytes.count)
            .map { "CAST(\($0) AS SQL_VARIANT)" }
    }

    // Nil for anything that is not such a description, a masked cell included: it goes into the dump as SQL.
    public init?(properties: String) {
        let parts = properties.split(separator: "|", omittingEmptySubsequences: false).map(String.init)
        guard parts.count == 5, let precision = Int(parts[1]), let scale = Int(parts[2]), let byteLength = Int(parts[3]),
              precision >= 0, scale >= 0, byteLength >= 0,
              parts[4].isEmpty || MSSQLDefinitionText.isCollationName(parts[4]) else { return nil }
        name = parts[0].lowercased()
        self.precision = precision
        self.scale = scale
        self.byteLength = byteLength
        collation = parts[4].isEmpty ? nil : parts[4]
    }

    // `text` as a literal of this type, or nil when the type does not hold it whole, as when masking replaced the value.
    public func literal(for text: String) -> String? {
        let fit = MSSQLVariantText(text)
        if fit.fixedTypes.contains(name) {
            return Self.cast(MSSQLStringLiteral.quoted(text), as: name)
        }
        if fit.languageReadTypes.contains(name) {
            let canonical = fit.withoutFractionZeros.replacingOccurrences(of: "T", with: " ")
            return "CONVERT(\(name.uppercased()), \(MSSQLStringLiteral.quoted(canonical)), 121)"
        }
        if let scaled = fit.scaledType, scaled.name == name, scale <= 7, scaled.fractionDigits <= scale {
            return Self.cast(MSSQLStringLiteral.quoted(text), as: "\(name)(\(scale))")
        }
        if let number = fit.decimal, name == "decimal" || name == "numeric" {
            guard (1...38).contains(precision), scale <= precision,
                  number.integerDigits <= precision - scale, number.fractionDigits <= scale else { return nil }
            return Self.cast(MSSQLStringLiteral.quoted(text), as: "\(name)(\(precision),\(scale))")
        }
        return characterLiteral(for: text)
    }

    // `hexLiteral` spells `count` bytes. A binary value shorter than its type would gain zero bytes.
    public func literal(forBytes hexLiteral: String, count: Int) -> String? {
        guard (1...8_000).contains(byteLength) else { return nil }
        switch name {
        case "varbinary" where count <= byteLength, "binary" where count == byteLength:
            return Self.cast(hexLiteral, as: "\(name)(\(byteLength))")
        default:
            return nil
        }
    }

    // A value read with U+FFFD holds a byte the client could not read, and a varchar would store it as `?`.
    private func characterLiteral(for text: String) -> String? {
        let isUnicode = name == "nchar" || name == "nvarchar"
        guard isUnicode || name == "char" || name == "varchar" else { return nil }
        let length = isUnicode ? byteLength / 2 : byteLength
        let isUTF8 = !isUnicode && collation?.uppercased().hasSuffix("_UTF8") == true
        guard (1...(isUnicode ? 4_000 : 8_000)).contains(length),
              isUTF8 ? text.utf8.count <= length : text.utf16.count <= length,
              MSSQLRowMatch.identifiesRow(text) else { return nil }
        let literal = MSSQLStringLiteral.quoted(text)
        return Self.cast(collation.map { "\(literal) COLLATE \($0)" } ?? literal, as: "\(name)(\(length))")
    }

    private static func cast(_ literal: String, as type: String) -> String {
        "CAST(\(literal) AS \(type.uppercased()))"
    }
}
