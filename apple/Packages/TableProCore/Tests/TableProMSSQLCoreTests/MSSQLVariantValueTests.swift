import Foundation
import Testing

@testable import TableProMSSQLCore

struct MSSQLVariantValueTests {
    @Test("sql_variant is recognized however the server spells it", arguments: ["sql_variant", "SQL_VARIANT", " sql_variant "])
    func recognizesVariant(typeName: String) {
        #expect(MSSQLVariantValue.isVariant(typeName: typeName))
    }

    @Test("Other types are not a variant", arguments: ["nvarchar(max)", "varbinary", "sql_variant_x", "int"])
    func otherTypes(typeName: String) {
        #expect(!MSSQLVariantValue.isVariant(typeName: typeName))
    }

    @Test("Text goes in through nvarchar(4000), not the max type a parameter is declared as")
    func textPlaceholder() {
        #expect(MSSQLVariantValue.placeholder(for: .text("a")) == "CAST(CAST(? AS NVARCHAR(4000)) AS SQL_VARIANT)")
        #expect(MSSQLVariantValue.placeholder(for: .null) == "CAST(CAST(? AS NVARCHAR(4000)) AS SQL_VARIANT)")
        #expect(MSSQLVariantValue.placeholder(for: .text(String(repeating: "é", count: 4_000))) != nil)
    }

    @Test("Bytes go in through varbinary(8000)")
    func binaryPlaceholder() {
        #expect(MSSQLVariantValue.placeholder(for: .bytes(Data([1, 2]))) == "CAST(CAST(? AS VARBINARY(8000)) AS SQL_VARIANT)")
        #expect(MSSQLVariantValue.placeholder(for: .bytes(Data(count: 8_000))) != nil)
    }

    @Test("Text too long for nvarchar goes in as varchar when every code page has its characters")
    func longText() {
        let text = String(repeating: "a", count: 8_000)
        #expect(MSSQLVariantValue.placeholder(for: .text(text)) == "CAST(CAST(? AS VARCHAR(8000)) AS SQL_VARIANT)")
        #expect(MSSQLVariantValue.literal(for: .text(text)) == "'\(text)'")
        #expect(MSSQLVariantValue.placeholder(for: .text(String(repeating: "é", count: 4_001))) == nil)
    }

    @Test("A value the cast would cut gets no placeholder")
    func tooLong() {
        #expect(MSSQLVariantValue.placeholder(for: .text(String(repeating: "a", count: 8_001))) == nil)
        #expect(MSSQLVariantValue.placeholder(for: .bytes(Data(count: 8_001))) == nil)
    }
}
