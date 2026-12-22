//
//  PostgreSQLRevokeBasis.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit

// What a table REVOKE from this session does to one grantee's column grants, as `fetchGrants(for:)` last read it.
nonisolated struct PostgreSQLRevokeBasis: Equatable, Sendable {
    // Removed with the table grant of the same privilege, so they are granted back.
    var takenAlong: [PluginGrantInfo] = []
    // Removed or kept depending on which of several roles PostgreSQL runs the revoke as, so a table revoke of that
    // privilege is refused.
    var undecided: [PluginGrantInfo] = []

    // What a review keeps: a read that differs in either list outdates the statements generated from this one. Names
    // go in as their bytes, since PostgreSQL keeps NFC and NFD spellings apart.
    var fingerprint: Data {
        var bytes: [UInt8] = []
        for (mark, grants) in [(UInt8(ascii: "t"), takenAlong), (UInt8(ascii: "u"), undecided)] {
            for fields in grants.map(Self.fields).sorted(by: { $0.lexicographicallyPrecedes($1) }) {
                bytes.append(mark)
                bytes += fields
            }
        }
        return Data(bytes)
    }

    // Each field ends in a zero byte, which no catalog name holds, so two grants never read as one.
    private static func fields(of grant: PluginGrantInfo) -> [UInt8] {
        let names: [String?] = switch grant.scope {
        case let .column(database, schema, table, column):
            [database, schema, table, column]
        case let .table(database, schema, table):
            [database, schema, table]
        default:
            []
        }
        var bytes = Array(grant.privilege.utf8) + [0, grant.isGrantable ? 1 : 0, 0]
        for name in names {
            // A missing name and an empty one stay apart.
            bytes += name.map { [1] + Array($0.utf8) } ?? [2]
            bytes.append(0)
        }
        return bytes
    }
}

// Either the statements a revoke runs, or why it is refused.
nonisolated enum PostgreSQLRevokePlan: Equatable, Sendable {
    case statements([String])
    case refused(String)

    var statements: [String]? {
        if case let .statements(statements) = self { return statements }
        return nil
    }

    var refusal: String? {
        if case let .refused(reason) = self { return reason }
        return nil
    }
}
