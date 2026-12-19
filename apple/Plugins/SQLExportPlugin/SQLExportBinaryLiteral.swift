//
//  SQLExportBinaryLiteral.swift
//  SQLExportPlugin
//

import Foundation
import TableProPluginKit

// The app's CompareSQLLiteral keeps the same spellings; a plugin cannot link app code. An unnamed engine keeps `X''`.
nonisolated internal enum SQLExportBinaryLiteral {
    // Oracle caps a string literal at 4,000 characters, two hex digits per byte: 2,000 stored, 2,001 is ORA-01704.
    internal static let oracleLiteralByteCeiling = 2_000

    internal static func exceedsLiteralCeiling(_ data: Data, databaseTypeId: String) -> Bool {
        databaseTypeId == "Oracle" && data.count > oracleLiteralByteCeiling
    }

    internal static func render(_ data: Data, databaseTypeId: String) -> String {
        let hex = hexString(data)
        if databaseTypeId == "SQL Server" {
            return "0x\(hex)"
        }
        if databaseTypeId == "Dameng" {
            // DM8 reads `X'..'` as an integer and a bare `0x` as a syntax error; `''` is an empty value, not NULL.
            return data.isEmpty ? "''" : "0x\(hex)"
        }
        if databaseTypeId == "Oracle" {
            // Oracle has no `X'..'` (ORA-00917), and `HEXTORAW('')` stores NULL, which a BLOB NOT NULL refuses.
            return data.isEmpty ? "EMPTY_BLOB()" : "HEXTORAW('\(hex)')"
        }
        if databaseTypeId == "DuckDB" {
            // DuckDB 1.5.2 stores `X'4142'` as the bytes of the text `x4142`.
            return "from_hex('\(hex)')"
        }
        switch SqlDialect.from(databaseTypeId: databaseTypeId) {
        case .postgres:
            // PostgreSQL reads `X'..'` as a bit string, and `'\x..'::bytea` stores other bytes with
            // standard_conforming_strings off, which a dump does not set. KingbaseES reads `decode` as Oracle's DECODE,
            // and Redshift has no bytea.
            if databaseTypeId == "KingbaseES" { return "'\\x\(hex)'::bytea" }
            if databaseTypeId == "Redshift" { return "from_hex('\(hex)')" }
            return "decode('\(hex)', 'hex')"
        default:
            return "X'\(hex)'"
        }
    }

    internal static func hexString(_ data: Data) -> String {
        PluginHexText.uppercase(data)
    }
}
