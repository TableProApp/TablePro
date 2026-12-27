import Foundation
import TableProPluginKit
import Testing

struct SQLExportOracleTemporalLiteralTests {
    private func row(_ value: String, type: String, databaseTypeId: String = "Oracle") -> String {
        SQLExportRowValueEncoder(
            columns: ["AT"], columnTypeNames: [type], excludedColumnNames: [], databaseTypeId: databaseTypeId,
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        ).render([.text(value)])
    }

    @Test("An Oracle date names its format, whatever the restoring session's is")
    func dates() {
        #expect(row("2020-01-31 01:00:00", type: "DATE") == "  (TO_DATE('2020-01-31 01:00:00', 'SYYYY-MM-DD HH24:MI:SS'))")
        #expect(row("-0044-03-15 00:00:00", type: "DATE") == "  (TO_DATE('-0044-03-15 00:00:00', 'SYYYY-MM-DD HH24:MI:SS'))")
    }

    @Test("An Oracle timestamp is a typed literal with its fraction and time zone", arguments: [
        ("TIMESTAMP(3)", "2020-01-01 01:02:03.456"),
        ("TIMESTAMP(6) WITH TIME ZONE", "2020-01-01 01:02:03.5 +02:00"),
        ("TIMESTAMP(6) WITH TIME ZONE", "2020-01-01 01:02:03 Europe/Paris"),
        ("TIMESTAMP(6) WITH LOCAL TIME ZONE", "2020-01-01 01:02:03"),
    ])
    func timestamps(type: String, value: String) {
        #expect(row(value, type: type) == "  (TIMESTAMP '\(value)')")
    }

    @Test("A year before AD 1 is signed, as Oracle reads it", arguments: [
        ("DATE", "0044-03-15 00:00:00 BC", "TO_DATE('-0044-03-15 00:00:00', 'SYYYY-MM-DD HH24:MI:SS')"),
        ("TIMESTAMP(6)", "0044-03-15 01:02:03.5 BC", "TIMESTAMP '-0044-03-15 01:02:03.5'"),
        ("TIMESTAMP(6) WITH TIME ZONE", "0044-03-15 01:02:03 +02:00 BC", "TIMESTAMP '-0044-03-15 01:02:03 +02:00'"),
    ])
    func beforeChrist(type: String, value: String, literal: String) {
        #expect(row(value, type: type) == "  (\(literal))")
    }

    @Test("Text in another shape, another type and another engine stay quoted")
    func others() {
        #expect(row("yesterday", type: "DATE") == "  ('yesterday')")
        #expect(row("2020-01-01 01:02:03 it's", type: "TIMESTAMP(6)") == "  ('2020-01-01 01:02:03 it''s')")
        #expect(row("2020-01-31 01:00:00", type: "VARCHAR2(30)") == "  ('2020-01-31 01:00:00')")
        #expect(row("2020-01-31 01:00:00", type: "DATE", databaseTypeId: "PostgreSQL") == "  ('2020-01-31 01:00:00')")
    }
}
