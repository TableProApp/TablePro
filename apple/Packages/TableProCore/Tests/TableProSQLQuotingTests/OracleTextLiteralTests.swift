import TableProSQLQuoting
import Testing

@Suite("An Oracle text value no client reads a command in")
struct OracleTextLiteralTests {
    @Test("A value on one line keeps its plain literal", arguments: ["", "a", "it's ; @x.sql", "/"])
    func oneLine(value: String) {
        #expect(OracleTextLiteral.withoutLineBreaks(value) == nil)
    }

    @Test("A line break goes in as a character the value does not have", arguments: [
        ("a\n;\nHOST id", "TRANSLATE('a|;|HOST id', '|', CHR(10))"),
        ("it's\r\n@x.sql", "TRANSLATE('it''s~|@x.sql', '|~', CHR(10)||CHR(13))"),
        ("a|b\nc", "TRANSLATE('a|b~c', '~', CHR(10))"),
        ("\r", "TRANSLATE('|', '|', CHR(13))"),
    ])
    func markers(value: String, literal: String) {
        #expect(OracleTextLiteral.withoutLineBreaks(value) == "\n\(literal)\n")
    }

    @Test("A value that has every marker is cut until one is free")
    func everyMarker() throws {
        let value = "|~^`#$%@!?*+=<>:_\nb"
        let literal = try #require(OracleTextLiteral.withoutLineBreaks(value))
        #expect(literal == "\n'|~^`#$%@!'||TRANSLATE('?*+=<>:_|b', '|', CHR(10))\n")
    }

    @Test("A long value is on lines a client takes, with every character once")
    func longValue() throws {
        let value = String(repeating: "đường\n", count: 400)
        let literal = try #require(OracleTextLiteral.withoutLineBreaks(value))
        let lines = literal.split(separator: "\n")
        #expect(lines.count == 2)
        #expect(lines.allSatisfy { $0.utf8.count < 4_900 })
        #expect(lines[1].hasPrefix("||TRANSLATE('"))
        #expect(literal.count(where: { $0 == "đ" }) == 400)
        #expect(literal.count(where: { $0 == "|" }) == 400 + 2 + 2)
    }
}
