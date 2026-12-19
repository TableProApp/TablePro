//
//  SQLExportBinaryLiteralTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

// PostgreSQL 17.11 answers `X'414243'` into bytea with "expression is of type bit".
struct SQLExportBinaryLiteralTests {
    private let sample = Data([0x41, 0x42, 0x43])

    @Test("MySQL and SQLite keep the hex literal they have always taken")
    func hexLiteralEnginesAreUnchanged() {
        for typeId in ["MySQL", "MariaDB", "TiDB", "OceanBase", "SQLite", "libSQL", "Turso", "Cloudflare D1"] {
            #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: typeId) == "X'414243'")
        }
    }

    // With standard_conforming_strings off, PostgreSQL 17.11 stored `'\x414243'::bytea` as `\x4134323433`.
    @Test("A true PostgreSQL-family engine gets decode, which means the same under either escape mode")
    func postgresUsesDecode() {
        for typeId in ["PostgreSQL", "Greenplum", "AlloyDB", "Citus", "CockroachDB", "PGlite"] {
            #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: typeId) == "decode('414243', 'hex')")
        }
    }

    // KingbaseES reads `decode('414243','hex')` as Oracle's DECODE(expr, search, result).
    @Test("KingbaseES takes the bytea cast, not decode")
    func kingbaseESUsesByteaCast() {
        #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: "KingbaseES") == "'\\x414243'::bytea")
    }

    // Redshift has no bytea; a VARBYTE takes `from_hex`.
    @Test("Redshift takes from_hex, not decode")
    func redshiftUsesFromHex() {
        #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: "Redshift") == "from_hex('414243')")
    }

    // Measured on DuckDB 1.5.2: X'414243' stores the bytes of the text x414243.
    @Test("DuckDB takes from_hex, which is the BLOB itself")
    func duckDBUsesFromHex() {
        #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: "DuckDB") == "from_hex('414243')")
        #expect(SQLExportBinaryLiteral.render(Data(), databaseTypeId: "DuckDB") == "from_hex('')")
    }

    @Test("SQL Server takes a 0x constant")
    func sqlServerUsesAHexConstant() {
        #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: "SQL Server") == "0x414243")
        #expect(SQLExportBinaryLiteral.render(Data(), databaseTypeId: "SQL Server") == "0x")
    }

    // Measured on DM 8.1: `X'ABCD'` is the integer 43981, a bare `0x` is -2007, and `''` stores an empty value.
    @Test("Dameng takes a 0x constant, and an empty value as an empty string")
    func damengUsesAHexConstant() {
        #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: "Dameng") == "0x414243")
        #expect(SQLExportBinaryLiteral.render(Data(), databaseTypeId: "Dameng") == "''")
        #expect(SQLExportBinaryLiteral.render(Data([0x00]), databaseTypeId: "Dameng") == "0x00")
    }

    // Oracle 26ai Free: `X'414243'` is ORA-00917; HEXTORAW is accepted into BLOB, RAW(2000) and LONG RAW alike.
    @Test("Oracle takes HEXTORAW, which it accepts for every binary type")
    func oracleUsesHextoraw() {
        #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: "Oracle") == "HEXTORAW('414243')")
    }

    // `HEXTORAW('')` stores NULL (ORA-01400 into BLOB NOT NULL); EMPTY_BLOB() stores length 0.
    @Test("An empty Oracle value is EMPTY_BLOB, which stores nothing rather than NULL")
    func oracleEmptyValueIsNotNull() {
        #expect(SQLExportBinaryLiteral.render(Data(), databaseTypeId: "Oracle") == "EMPTY_BLOB()")
    }

    // Measured: 2,000 bytes stored, 2,001 is ORA-01704. Such a value is written anyway and counted.
    @Test("A value past Oracle's literal ceiling is flagged, and only on Oracle")
    func oracleLiteralCeilingIsReported() {
        let atCeiling = Data(repeating: 0xAB, count: SQLExportBinaryLiteral.oracleLiteralByteCeiling)
        let overCeiling = Data(repeating: 0xAB, count: SQLExportBinaryLiteral.oracleLiteralByteCeiling + 1)

        #expect(SQLExportBinaryLiteral.oracleLiteralByteCeiling == 2_000)
        #expect(!SQLExportBinaryLiteral.exceedsLiteralCeiling(atCeiling, databaseTypeId: "Oracle"))
        #expect(SQLExportBinaryLiteral.exceedsLiteralCeiling(overCeiling, databaseTypeId: "Oracle"))
        #expect(!SQLExportBinaryLiteral.exceedsLiteralCeiling(Data(), databaseTypeId: "Oracle"))

        for typeId in ["MySQL", "PostgreSQL", "SQLite", "SQL Server", "Dameng"] {
            #expect(!SQLExportBinaryLiteral.exceedsLiteralCeiling(overCeiling, databaseTypeId: typeId))
        }
    }

    @Test("An unlisted engine keeps the hex literal")
    func unlistedEnginesFallBackToHex() {
        for typeId in ["Snowflake", "Trino", "ClickHouse", "Teradata", "SomeFuturePlugin"] {
            #expect(SQLExportBinaryLiteral.render(sample, databaseTypeId: typeId) == "X'414243'")
        }
    }

    // Each header rebuilds the encoder, and only the last one's count used to reach the tally.
    @Test("Each segment's unrepresentable values are counted, not just the last one's")
    func everySegmentsCountIsKept() {
        let over = Data(repeating: 0xAB, count: SQLExportBinaryLiteral.oracleLiteralByteCeiling + 1)
        func encoder() -> SQLExportRowValueEncoder {
            SQLExportRowValueEncoder(
                columns: ["payload"], columnTypeNames: ["BLOB"], excludedColumnNames: [],
                databaseTypeId: "Oracle", escapeStringLiteral: { $0 })
        }

        let first = encoder()
        _ = first.render([.bytes(over)])
        let second = encoder()
        _ = second.render([.text("small")])

        #expect(first.unrepresentableValues.total == 1)
        #expect(second.unrepresentableValues.total == 0, "a fresh segment starts its own count")

        var tally = SQLExportStatementTally()
        tally.unrepresentableValues += first.unrepresentableValues.total
        tally.unrepresentableValues += second.unrepresentableValues.total
        #expect(tally.unrepresentableValues == 1, "the earlier segment's value must survive")
    }

    @Test("The hex is uppercase, two characters per byte, for every byte value")
    func hexCoversEveryByte() {
        #expect(SQLExportBinaryLiteral.hexString(Data()) == "")
        #expect(SQLExportBinaryLiteral.hexString(Data([0x00])) == "00")
        #expect(SQLExportBinaryLiteral.hexString(Data([0xFF])) == "FF")
        #expect(SQLExportBinaryLiteral.hexString(Data([0x0F, 0xF0])) == "0FF0")

        let everyByte = Data((0 ... 255).map { UInt8($0) })
        let hex = SQLExportBinaryLiteral.hexString(everyByte)
        #expect(hex.utf8.count == 512)
        #expect(hex == everyByte.map { String(format: "%02X", $0) }.joined())
    }

    // A driver hands back slices whose indices do not start at zero.
    @Test("A slice of a larger buffer renders its own bytes")
    func slicesRenderTheirOwnBytes() {
        let backing = Data((0 ..< 300).map { UInt8($0 % 256) })
        let slice = backing[100 ..< 104]
        #expect(SQLExportBinaryLiteral.hexString(slice) == "64656667")
    }
}
