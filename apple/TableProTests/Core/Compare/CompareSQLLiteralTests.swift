//
//  CompareSQLLiteralTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class NoBackslashEscapesDriver: PluginDriverStub, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }
    var sessionLexicalState: PluginSessionLexicalState? {
        PluginSessionLexicalState(determined: [.backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes], enabled: [])
    }
}

private final class TypedLiteralDriver: PluginDriverStub, @unchecked Sendable {
    func literal(for value: PluginCellValue, valueType: String) -> String? {
        value.asText == "x" ? nil : "\(valueType)<\(value.asText ?? "")>"
    }
}

struct CompareSQLLiteralTests {
    private let png = Data([0x89, 0x50, 0x4E, 0x47])

    // The script is also copied and saved with no mode declared: spelled for the session, `x\` would end its literal
    // when it runs in the default mode.
    @Test
    func mysqlTextKeepsItsOwnSetUnderNoBackslashEscapes() {
        let literal = CompareSQLLiteral.textLiteral(
            "x\\", columnType: nil, databaseType: .mysql, driver: NoBackslashEscapesDriver()
        )
        #expect(literal == #"'x\\'"#)
    }

    @Test
    func mysqlKeyLookupUsesTheSessionsEscapes() {
        let literal = CompareSQLLiteral.textLiteral(
            "x\\", columnType: nil, databaseType: .mysql, driver: NoBackslashEscapesDriver(), keptInScript: false
        )
        #expect(literal == #"'x\'"#)
    }

    // Quoted, MySQL stores and compares a BIT value as its characters' bytes, so a synced 5 lands as 53.
    @Test
    func mysqlBitIsWrittenAsItsNumber() {
        let driver = NoBackslashEscapesDriver()
        let bits = ColumnTypeClassifier(family: .mysql).classify(rawTypeName: "BIT(8)")
        #expect(bits == .integer(rawType: "BIT(8)"))
        for type in [DatabaseType.mysql, .mariadb] {
            #expect(CompareSQLLiteral.textLiteral("5", columnType: bits, databaseType: type, driver: driver) == "5")
            #expect(CompareSQLLiteral.literal(
                for: .text("170"), columnType: bits, databaseType: type, driver: driver, keptInScript: false
            ) == "170")
        }
        #expect(CompareSQLLiteral.textLiteral("abc", columnType: bits, databaseType: .mysql, driver: driver) == "'abc'")
        #expect(CompareSQLLiteral.textLiteral("+5", columnType: bits, databaseType: .mysql, driver: driver) == "'+5'")
        #expect(CompareSQLLiteral.textLiteral("-1", columnType: bits, databaseType: .mysql, driver: driver) == "-1")
    }

    @Test
    func mysqlOneBitFlagIsWrittenAsItsNumber() {
        let driver = NoBackslashEscapesDriver()
        let flag = ColumnTypeClassifier(family: .mysql).classify(rawTypeName: "BIT")
        #expect(flag.isBooleanType)
        #expect(CompareSQLLiteral.textLiteral("1", columnType: flag, databaseType: .mysql, driver: driver) == "1")
        #expect(CompareSQLLiteral.textLiteral("-1", columnType: flag, databaseType: .mysql, driver: driver) == "'-1'")
    }

    @Test
    func otherBooleansAndBitStringsStayQuoted() {
        let driver = NoBackslashEscapesDriver()
        let tinyint = ColumnTypeClassifier(family: .mysql).classify(rawTypeName: "TINYINT(1)")
        #expect(CompareSQLLiteral.textLiteral("1", columnType: tinyint, databaseType: .mysql, driver: driver) == "'1'")
        let bit = ColumnTypeClassifier(family: .postgres).classify(rawTypeName: "bit(8)")
        #expect(CompareSQLLiteral.textLiteral("5", columnType: bit, databaseType: .postgresql, driver: driver) != "5")
    }

    @Test
    func bitStringEnginesKeepTheDefaultSpelling() throws {
        for type in [DatabaseType.mysql, .mariadb, .tidb, .databend, .oceanbase, .sqlite, .clickhouse, .libsql, .turso, .cloudflareD1] {
            let literal = try #require(CompareSQLLiteral.binaryLiteral(for: png, databaseType: type))
            #expect(literal == "X'89504E47'", "\(type.rawValue) uses a bit-string literal")
        }
    }

    @Test
    func duckDBDecodesHexWithUnhex() throws {
        let literal = try #require(CompareSQLLiteral.binaryLiteral(for: png, databaseType: .duckdb))
        #expect(literal == "unhex('89504E47')")
    }

    // Without `N`, a non-Unicode collation writes `?` into the target.
    @Test
    func textLiteralsCarryTheSQLServerPrefix() {
        #expect(CompareSQLLiteral.prefixed("'日本語'", databaseType: .mssql) == "N'日本語'")
        #expect(CompareSQLLiteral.prefixed("'abc'", databaseType: .mysql) == "'abc'")
    }

    // `N` in front of `NULL` or a bare number is a syntax error.
    @Test
    func onlyQuotedLiteralsTakeThePrefix() {
        #expect(CompareSQLLiteral.prefixed("NULL", databaseType: .mssql) == "NULL")
        #expect(CompareSQLLiteral.prefixed("42", databaseType: .mssql) == "42")
        #expect(CompareSQLLiteral.prefixed("0x89504E47", databaseType: .mssql) == "0x89504E47")
    }

    // `'\x…'::bytea` reads its backslash by `standard_conforming_strings`, and with that off a sync stored other bytes.
    @Test
    func postgresFamilyDecodesHex() throws {
        for type in [DatabaseType.postgresql, .cockroachdb, .pglite] {
            let literal = try #require(CompareSQLLiteral.binaryLiteral(for: png, databaseType: type))
            #expect(literal == "decode('89504E47', 'hex')", "\(type.rawValue) decodes hex")
        }
    }

    // KingbaseES documents `decode` only as Oracle's DECODE; its bytea decoder is not the PostgreSQL one.
    @Test
    func kingbaseKeepsTheByteaLiteral() {
        #expect(CompareSQLLiteral.binaryLiteral(for: png, databaseType: .kingbasees) == "'\\x89504E47'::bytea")
    }

    // Redshift has no bytea, and its DECODE is the CASE-like one; a binary column there is VARBYTE.
    @Test
    func redshiftReadsHexIntoVarbyte() {
        #expect(CompareSQLLiteral.binaryLiteral(for: png, databaseType: .redshift) == "from_hex('89504E47')")
    }

    @Test
    func sQLServerUsesZeroX() throws {
        let literal = try #require(CompareSQLLiteral.binaryLiteral(for: png, databaseType: .mssql))

        #expect(literal == "0x89504E47")
    }

    @Test
    func oracleUsesHexToRaw() throws {
        let literal = try #require(CompareSQLLiteral.binaryLiteral(for: png, databaseType: .oracle))

        #expect(literal == "HEXTORAW('89504E47')")
    }

    // `HEXTORAW('')` stores NULL, and a `BLOB NOT NULL` refuses it.
    @Test
    func oracleWritesAnEmptyValueAsAnEmptyBlob() {
        #expect(CompareSQLLiteral.binaryLiteral(for: Data(), databaseType: .oracle) == "EMPTY_BLOB()")
    }

    // Measured on DM 8.1: `X'ABCD'` is the integer 43981, so a sync stored other bytes without an error.
    @Test
    func damengWritesAZeroXConstant() {
        #expect(CompareSQLLiteral.binaryStyle(for: .dameng) == .zeroXEmptyAsString)
        #expect(CompareSQLLiteral.binaryLiteral(for: png, databaseType: .dameng) == "0x89504E47")
        #expect(CompareSQLLiteral.binaryLiteral(for: Data([0x00]), databaseType: .dameng) == "0x00")
    }

    // A bare `0x` is -2007 on DM 8.1, and `''` stores an empty value rather than NULL.
    @Test
    func damengWritesAnEmptyValueAsAnEmptyString() {
        #expect(CompareSQLLiteral.binaryLiteral(for: Data(), databaseType: .dameng) == "''")
    }

    @Test
    func aDamengBinaryCellGoesThroughTheSameSpelling() {
        let driver = NoBackslashEscapesDriver()
        #expect(CompareSQLLiteral.literal(
            for: .bytes(png), columnType: nil, databaseType: .dameng, driver: driver
        ) == "0x89504E47")
        #expect(CompareSQLLiteral.literal(
            for: .bytes(Data()), columnType: nil, databaseType: .dameng, driver: driver
        ) == "''")
    }

    // Nil hands the value to the driver's own spelling.
    @Test
    func anUnnamedEngineHasNoOpinion() {
        #expect(CompareSQLLiteral.binaryLiteral(for: png, databaseType: DatabaseType(rawValue: "Whatever")) == nil)
    }

    @Test
    func emptyDataStillProducesAValidLiteral() throws {
        let literal = try #require(CompareSQLLiteral.binaryLiteral(for: Data(), databaseType: .postgresql))

        #expect(literal == "decode('', 'hex')")
    }

    @Test
    func theDriverWritesAValueOfATypeItKnows() {
        let driver = TypedLiteralDriver()
        let made = ColumnType.timestamp(rawType: "TIMESTAMP(0)")
        for keptInScript in [true, false] {
            #expect(CompareSQLLiteral.literal(
                for: "2020", columnType: made, databaseType: .oracle, driver: driver, keptInScript: keptInScript
            ) == "TIMESTAMP(0)<2020>")
        }
        #expect(CompareSQLLiteral.literal(for: .null, columnType: made, databaseType: .oracle, driver: driver) == "NULL")
        #expect(CompareSQLLiteral.literal(for: "x", columnType: made, databaseType: .oracle, driver: driver) == "'x'")
        #expect(CompareSQLLiteral.literal(for: "a", columnType: nil, databaseType: .oracle, driver: driver) == "'a'")
    }
}
