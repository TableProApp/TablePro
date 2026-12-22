//
//  SQLExportNationalLiteralTests.swift
//  FormatPluginTests
//

import Foundation
import TableProPluginKit
import Testing

// Measured on SQL Server 2022: '日本' into an nvarchar column restores as ??, N'日本' as 日本. db-lib reports that
// column as varchar, so every text literal is national.
struct SQLExportNationalLiteralTests {
    private func encoder(databaseTypeId: String) -> SQLExportRowValueEncoder {
        SQLExportRowValueEncoder(
            columns: ["n", "d", "i"],
            columnTypeNames: ["varchar", "date", "int"],
            excludedColumnNames: [],
            databaseTypeId: databaseTypeId,
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )
    }

    @Test("Every SQL Server text literal is N''; a number stays bare")
    func sqlServerTextIsNational() {
        let row = encoder(databaseTypeId: "SQL Server").render([.text("日本'"), .text("2026-10-20"), .text("7")])
        #expect(row == "  (N'日本''', N'2026-10-20', 7)")
    }

    @Test("Other engines keep the plain literal")
    func otherEnginesArePlain() {
        let row = encoder(databaseTypeId: "PostgreSQL").render([.text("日本"), .text("2026-10-20"), .text("7")])
        #expect(row == "  ('日本', '2026-10-20', 7)")
    }

    // In one VALUES list SQL Server converts the bytes beside N'a' to nvarchar; each literal cast to sql_variant keeps
    // its own type.
    @Test("A SQL Server sql_variant literal is cast to sql_variant, NULL stays bare")
    func sqlServerVariantKeepsEachLiteralsType() {
        let encoder = SQLExportRowValueEncoder(
            columns: ["v", "n"],
            columnTypeNames: ["sql_variant", "nvarchar"],
            excludedColumnNames: [],
            databaseTypeId: "SQL Server",
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )

        #expect(encoder.render([.text("a"), .text("a")]) == "  (CAST(N'a' AS SQL_VARIANT), N'a')")
        #expect(encoder.render([.bytes(Data([0x00, 0xFF])), .null]) == "  (CAST(0x00FF AS SQL_VARIANT), NULL)")
        #expect(encoder.render([.null, .null]) == "  (NULL, NULL)")
    }

    @Test("Another engine's sql_variant-named column is written as it was")
    func otherEnginesDoNotCastToVariant() {
        let encoder = SQLExportRowValueEncoder(
            columns: ["v"],
            columnTypeNames: ["SQL_VARIANT"],
            excludedColumnNames: [],
            databaseTypeId: "PostgreSQL",
            escapeStringLiteral: { $0 }
        )

        #expect(encoder.render([.text("a")]) == "  ('a')")
    }
}
