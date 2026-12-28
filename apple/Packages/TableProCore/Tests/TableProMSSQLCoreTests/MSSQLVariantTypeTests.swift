import Foundation
import TableProMSSQLCore
import Testing

struct MSSQLVariantTypeTests {
    private func literal(_ properties: String, _ text: String) throws -> String? {
        try #require(MSSQLVariantType(properties: properties)).literal(for: text)
    }

    @Test("A value is written as the type it holds, with the type's own precision, scale and length", arguments: [
        ("int|10|0|4|", "1", "CAST(N'1' AS INT)"),
        ("bigint|19|0|8|", "-9223372036854775808", "CAST(N'-9223372036854775808' AS BIGINT)"),
        ("tinyint|3|0|1|", "255", "CAST(N'255' AS TINYINT)"),
        ("bit|1|0|1|", "1", "CAST(N'1' AS BIT)"),
        ("decimal|10|4|9|", "-0.5000", "CAST(N'-0.5000' AS DECIMAL(10,4))"),
        ("numeric|18|0|9|", "12", "CAST(N'12' AS NUMERIC(18,0))"),
        ("money|19|4|8|", "-1.0000", "CAST(N'-1.0000' AS MONEY)"),
        ("money|19|4|8|", "-922337203685477.5808", "CAST(N'-922337203685477.5808' AS MONEY)"),
        ("smallmoney|10|4|4|", "-214748.3648", "CAST(N'-214748.3648' AS SMALLMONEY)"),
        ("float|53|0|8|", "1.7976931348623157e+308", "CAST(N'1.7976931348623157e+308' AS FLOAT)"),
        ("real|24|0|4|", "1.5", "CAST(N'1.5' AS REAL)"),
        ("date|10|0|3|", "9999-12-31", "CAST(N'9999-12-31' AS DATE)"),
        ("time|11|2|3|", "23:59:59.1200000", "CAST(N'23:59:59.1200000' AS TIME(2))"),
        ("datetime2|23|3|7|", "2026-10-20 15:22:20.1230000", "CAST(N'2026-10-20 15:22:20.1230000' AS DATETIME2(3))"),
        ("datetimeoffset|34|7|10|", "2026-10-20T15:22:20.1234567+05:30",
         "CAST(N'2026-10-20T15:22:20.1234567+05:30' AS DATETIMEOFFSET(7))"),
        ("datetime|23|3|8|", "2026-10-20 15:22:20.123", "CONVERT(DATETIME, N'2026-10-20 15:22:20.123', 121)"),
        ("smalldatetime|16|0|4|", "2026-10-20 15:20:00.000", "CONVERT(SMALLDATETIME, N'2026-10-20 15:20:00', 121)"),
        ("uniqueidentifier|0|0|16|", "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11",
         "CAST(N'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11' AS UNIQUEIDENTIFIER)"),
        ("nvarchar|0|0|100|", "it's", "CAST(N'it''s' AS NVARCHAR(50))"),
        ("nvarchar|0|0|20|", "", "CAST(N'' AS NVARCHAR(10))"),
        ("char|0|0|5|", "ab   ", "CAST(N'ab   ' AS CHAR(5))"),
        ("varchar|0|0|20|Chinese_PRC_CI_AS", "价格 €", "CAST(N'价格 €' COLLATE Chinese_PRC_CI_AS AS VARCHAR(20))"),
    ])
    func writesTheHeldType(properties: String, text: String, expected: String) throws {
        #expect(try literal(properties, text) == expected)
    }

    @Test("A value the type does not hold whole, as a masked one, gets no typed literal", arguments: [
        ("int|10|0|4|", "****"), ("int|10|0|4|", ""), ("int|10|0|4|", "1.5"), ("decimal|5|2|5|", "1234.5"),
        ("decimal|5|2|5|", "1.234"), ("bit|1|0|1|", "5"), ("money|19|4|8|", "1,5"), ("date|10|0|3|", "****"),
        ("nvarchar|0|0|4|", "abc"), ("varchar|0|0|20|", "a\u{FFFD}"),
        ("varchar|0|0|8|Latin1_General_100_CI_AS_SC_UTF8", "••••1234"), ("varbinary|0|0|10|", "0x00"), ("json|0|0|4|", "1"),
        ("int|10|0|4|", "123456789012"), ("float|53|0|8|", "123456e78901"), ("smallmoney|10|4|4|", "214748.3648"),
    ])
    func refusesWhatDoesNotFit(properties: String, text: String) throws {
        #expect(try literal(properties, text) == nil)
    }

    // What a column of an ordinary type passes, which keeps the literal its value already gets.
    @Test("A column's own type name is not a held type", arguments: ["nvarchar(50)", "int", "sql_variant", ""])
    func ignoresColumnTypeNames(typeName: String) {
        #expect(MSSQLVariantType.storing("1", properties: typeName) == nil)
    }

    @Test("Bytes keep a varbinary's length, and a binary's only when they fill it")
    func bytes() throws {
        let varbinary = try #require(MSSQLVariantType(properties: "varbinary|0|0|10|"))
        #expect(varbinary.literal(forBytes: "0x00FF", count: 2) == "CAST(0x00FF AS VARBINARY(10))")
        #expect(varbinary.literal(forBytes: "0x", count: 11) == nil)
        let binary = try #require(MSSQLVariantType(properties: "binary|0|0|2|"))
        #expect(binary.literal(forBytes: "0x00FF", count: 2) == "CAST(0x00FF AS BINARY(2))")
        #expect(binary.literal(forBytes: "0x00", count: 1) == nil)
        #expect(try #require(MSSQLVariantType(properties: "int|10|0|4|")).literal(forBytes: "0x00", count: 1) == nil)
    }

    @Test("Text that is not such a description is refused, since it goes into the dump as SQL", arguments: [
        "", "int", "int|10|0|4", "int|x|0|4|", "int|10|0|-4|", "varchar|0|0|20|X); DROP TABLE t; --", "•••••",
    ])
    func refusesOtherText(properties: String) {
        #expect(MSSQLVariantType(properties: properties) == nil)
    }

    // Without its collation, a Chinese varchar restored into a Latin database is stored as `?`.
    @Test("The description names each property, the database's own collation included")
    func expression() {
        let sql = MSSQLVariantType.propertiesExpression(ofColumn: "[v]")
        for property in ["BaseType", "Precision", "Scale", "MaxLength", "Collation"] {
            #expect(sql.contains("SQL_VARIANT_PROPERTY([v], '\(property)')"))
        }
        #expect(!sql.contains("DATABASEPROPERTYEX"))
        #expect(sql.hasSuffix(" AS SQL_VARIANT)"))
    }

    private func described(_ type: MSSQLColumnType, isNumeric: Bool = false, _ bytes: [UInt8]) -> String? {
        bytes.withUnsafeBytes { MSSQLVariantType.properties(of: type, isNumeric: isNumeric, bytes: $0) }
    }

    @Test("A value read through db-lib is described with what its bytes say of the type")
    func describesReadValues() {
        #expect(described(.int, [1, 0, 0, 0]) == "int|0|0|4|")
        #expect(described(.smallMoney, [1, 0, 0, 0]) == "smallmoney|0|0|4|")
        #expect(described(.decimal, [10, 4, 0, 1]) == "decimal|10|4|0|")
        #expect(described(.decimal, isNumeric: true, [38, 0, 0, 1]) == "numeric|38|0|0|")
        let time = [UInt8](repeating: 0, count: 14) + [0x03, 0x80]
        #expect(described(.time, time) == "time|0|3|0|")
        #expect(described(.dateTimeOffset, time) == "datetimeoffset|0|3|0|")
    }

    @Test("A value whose type db-lib does not name whole is described as nothing")
    func describesNoText() {
        for type in [MSSQLColumnType.varchar, .nvarchar, .char, .binary, .varbinary, .sqlVariant, .unknown(1)] {
            #expect(described(type, [65, 66]) == nil)
        }
        #expect(described(.decimal, [10]) == nil)
        #expect(described(.time, [0, 0]) == nil)
    }

    @Test("A copied value is stored as its type, and one the type does not hold gets no literal")
    func storesACopy() {
        #expect(MSSQLVariantType.storing("1", properties: "int|0|0|4|") == "CAST(CAST(N'1' AS INT) AS SQL_VARIANT)")
        #expect(MSSQLVariantType.storing("1.50", properties: "decimal|5|2|0|")
            == "CAST(CAST(N'1.50' AS DECIMAL(5,2)) AS SQL_VARIANT)")
        #expect(MSSQLVariantType.storing("abc", properties: "int|0|0|4|") == nil)
        #expect(MSSQLVariantType.storing("1", properties: "int") == nil)
    }
}
