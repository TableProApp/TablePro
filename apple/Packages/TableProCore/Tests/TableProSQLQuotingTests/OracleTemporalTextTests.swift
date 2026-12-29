import TableProSQLQuoting
import Testing

@Suite("An Oracle date as the grid shows it")
struct OracleTemporalTextTests {
    @Test("Each type is written with the digits and the zone its cells show", arguments: [
        ("DATE", "TO_CHAR(c, 'YYYY-MM-DD HH24:MI:SS')"),
        // What the Mac classifies a DATE as; FF on a DATE raises ORA-01821.
        ("TIMESTAMP(0)", "TO_CHAR(c, 'YYYY-MM-DD HH24:MI:SS')"),
        ("timestamp(6)", "TO_CHAR(c, 'YYYY-MM-DD HH24:MI:SS.FF')"),
        ("TIMESTAMP", "TO_CHAR(c, 'YYYY-MM-DD HH24:MI:SS.FF')"),
        (
            "TIMESTAMP(3) WITH LOCAL TIME ZONE",
            "TO_CHAR(CAST(c AS TIMESTAMP(3) WITH TIME ZONE), 'YYYY-MM-DD HH24:MI:SS.FFTZH:TZM')"
        ),
        (
            "TIMESTAMP(0) WITH TIME ZONE",
            """
            CASE WHEN TO_CHAR(c, 'TZR') LIKE '%:%' THEN TO_CHAR(c, 'YYYY-MM-DD HH24:MI:SSTZH:TZM') \
            ELSE REGEXP_REPLACE(TO_CHAR(c, 'YYYY-MM-DD HH24:MI:SS.FF9'), '([.]0{9}|(000){1,2})$') || TO_CHAR(c, ' TZR') END
            """
        ),
    ])
    func expressions(typeName: String, expected: String) {
        #expect(OracleTemporalText.expression("c", typeName: typeName) == expected)
    }

    @Test("Only a type that can show a region ignores case")
    func regionsIgnoreCase() {
        #expect(OracleTemporalText.ignoresCase(typeName: "TIMESTAMP(6) WITH TIME ZONE"))
        #expect(!OracleTemporalText.ignoresCase(typeName: "TIMESTAMP(6) WITH LOCAL TIME ZONE"))
        #expect(!OracleTemporalText.ignoresCase(typeName: "DATE"))
        #expect(!OracleTemporalText.ignoresCase(typeName: "VARCHAR2(20)"))
    }

    @Test("A type that holds no date has no such text", arguments: ["", "VARCHAR2(20)", "INTERVAL DAY(2) TO SECOND(6)", "NUMBER(9)"])
    func otherTypes(typeName: String) {
        #expect(OracleTemporalText.expression("c", typeName: typeName) == nil)
    }

    @Test("A value with an offset or a region is written in its zone", arguments: [
        ("2024-01-02 03:04:05.500000+07:00", "TIMESTAMP '2024-01-02 03:04:05.500000 +07:00'"),
        ("2024-01-02T03:04:05 -03:30", "TIMESTAMP '2024-01-02 03:04:05 -03:30'"),
        (
            "2024-07-02 03:04:05.500 Europe/Paris",
            "TO_TIMESTAMP_TZ('2024-07-02 03:04:05.500 Europe/Paris', 'SYYYY-MM-DD HH24:MI:SS.FF TZR TZD')"
        ),
        (
            "2024-10-27 02:30:00 Europe/Paris CET",
            "TO_TIMESTAMP_TZ('2024-10-27 02:30:00 Europe/Paris CET', 'SYYYY-MM-DD HH24:MI:SS.FF TZR TZD')"
        ),
    ])
    func zoned(text: String, literal: String) {
        #expect(OracleTemporalText.zonedLiteral(text) == literal)
        #expect(OracleTemporalText.namesRegion(text) == literal.hasPrefix("TO_TIMESTAMP_TZ"))
    }

    @Test("Any other text is not written as a moment in a zone", arguments: [
        "", "2024-01-02", "2024-01-02 03:04:05", "2024-01-02 03:04:05.5", "2024-01-02 03:04+07:00",
        "2024-01-02 03:04:05 PM", "0044-03-15 12:00:00 BC", "2024-01-02 03:04:05+07:00'",
        "2024-01-02 03:04:05 Europe/Paris') --", "2024-01-02 03:04:05 Paris'\u{0301}",
    ])
    func unzoned(text: String) {
        #expect(OracleTemporalText.zonedLiteral(text) == nil)
        #expect(!OracleTemporalText.namesRegion(text))
    }
}
