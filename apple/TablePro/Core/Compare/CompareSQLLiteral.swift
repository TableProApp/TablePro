//
//  CompareSQLLiteral.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLQuoting

internal enum CompareSQLLiteral {
    internal static func literal(
        for value: PluginCellValue,
        columnType: ColumnType?,
        databaseType: DatabaseType,
        driver: any PluginDatabaseDriver,
        keptInScript: Bool = true
    ) -> String {
        switch value {
        case .null:
            return "NULL"
        case .bytes(let data):
            return binaryLiteral(for: data, databaseType: databaseType) ?? driver.sqlLiteral(for: value)
        case .text(let text):
            return textLiteral(
                text, columnType: columnType, databaseType: databaseType, driver: driver, keptInScript: keptInScript
            )
        }
    }

    // Typed by the target column: PluginKit's default wrote a VARCHAR `'007'` bare, which MySQL matched to every 7.
    internal static func textLiteral(
        _ text: String,
        columnType: ColumnType?,
        databaseType: DatabaseType,
        driver: any PluginDatabaseDriver,
        keptInScript: Bool = true
    ) -> String {
        if let literal = columnType?.rawType.flatMap({ driver.literal(for: .text(text), valueType: $0) }) {
            return literal
        }
        if let columnType, ColumnTypeSQLQuoting.isNumericLiteral(text, for: columnType) {
            return text
        }
        if isBitNumber(text, columnType: columnType, databaseType: databaseType) {
            return text
        }
        if keptInScript, databaseType == .oracle, let literal = OracleTextLiteral.withoutLineBreaks(text) {
            return literal
        }
        // ClickHouse and MySQL read a backslash as one, so a value ending in `\'` left single closed the literal early
        // (#3777). The script is also copied and saved with no mode declared, so there MySQL gets its own set; a lookup
        // that only runs takes the session's escapes, so it finds a key holding a backslash.
        let session = driver.sessionLexicalState
        let escapes = keptInScript
            ? SQLLexicalResolver.keptTextStringEscapes(for: databaseType, session: session)
            : SQLLexicalResolver.stringEscapes(for: databaseType, session: session)
        return prefixed(SQLQuoting.stringLiteral(text, escapes: escapes), databaseType: databaseType)
    }

    // MySQL reads a BIT back as the number it holds and takes a quoted one as its characters' bytes: '5' is 53.
    private static func isBitNumber(_ text: String, columnType: ColumnType?, databaseType: DatabaseType) -> Bool {
        let family = SQLTypeFamily.of(databaseType)
        guard family.readsBitsAsDecimal, case .boolean(let rawType)? = columnType, let rawType,
              case .bitString = SQLTypeParser.parse(rawType, family: family).kind else { return false }
        return UInt64(text) != nil && text.allSatisfy { $0.isASCII && $0.isNumber }
    }

    // `N` in front of `NULL` or a bare number is a syntax error, so the opening quote decides.
    internal static func prefixed(_ literal: String, databaseType: DatabaseType) -> String {
        guard literal.unicodeScalars.first == "'" else { return literal }
        return SQLStringLiteralPrefix.forDatabaseType(databaseType) + literal
    }

    // Shared by Compare & Sync and Copy as SQL. `SQLExportBinaryLiteral` in the SQL export plugin holds the
    // measurements behind each spelling; the plugin cannot link app code, so it keeps its own copy.
    internal static func binaryLiteral(for data: Data, databaseType: DatabaseType) -> String? {
        let hex = data.uppercaseHex()
        switch binaryStyle(for: databaseType) {
        case .bitString:
            return "X'\(hex)'"
        case .postgresBytea:
            return postgresFamilyBinaryLiteral(hex: hex, databaseType: databaseType)
        case .zeroX:
            return "0x\(hex)"
        case .zeroXEmptyAsString:
            // DM8 reads a bare `0x` as a syntax error, and `''` as an empty binary rather than NULL.
            return data.isEmpty ? "''" : "0x\(hex)"
        case .hexToRaw:
            // `HEXTORAW('')` stores NULL, which a `BLOB NOT NULL` refuses.
            return data.isEmpty ? "EMPTY_BLOB()" : "HEXTORAW('\(hex)')"
        case .unhexFunction:
            return "unhex('\(hex)')"
        case .unknown:
            return nil
        }
    }

    // `'\x…'::bytea` follows `standard_conforming_strings`: with it off the server stores the text's bytes. KingbaseES
    // documents `decode` only as Oracle's DECODE, so it keeps the bytea literal; Redshift has no bytea and reads VARBYTE.
    private static func postgresFamilyBinaryLiteral(hex: String, databaseType: DatabaseType) -> String {
        switch databaseType {
        case .kingbasees:
            return "'\\x\(hex)'::bytea"
        case .redshift:
            return "from_hex('\(hex)')"
        default:
            return "decode('\(hex)', 'hex')"
        }
    }

    internal enum BinaryStyle {
        case bitString
        case postgresBytea
        case zeroX
        case zeroXEmptyAsString
        case hexToRaw
        case unhexFunction
        case unknown
    }

    // PluginKit's default `X'..'` is a bit string on PostgreSQL and an integer on DM8, and no driver overrides it.
    internal static func binaryStyle(for databaseType: DatabaseType) -> BinaryStyle {
        switch databaseType {
        case .mysql, .mariadb, .tidb, .databend, .oceanbase, .starrocks, .sqlite, .clickhouse, .libsql, .turso,
             .cloudflareD1:
            return .bitString
        case .duckdb:
            return .unhexFunction
        case .postgresql, .cockroachdb, .redshift, .pglite, .kingbasees:
            return .postgresBytea
        case .mssql:
            return .zeroX
        case .dameng:
            return .zeroXEmptyAsString
        case .oracle:
            return .hexToRaw
        default:
            return .unknown
        }
    }
}
