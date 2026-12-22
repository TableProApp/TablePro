//
//  PostgreSQLRevokeBasis.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit

// What a REVOKE of one privilege from this session does to each of one grantee's grants, as `fetchGrants(for:)` last read
// it: PostgreSQL removes only the grants made by the role it runs the statement as.
nonisolated struct PostgreSQLRevokeBasis: Equatable, Sendable {
    struct Held: Equatable, Sendable {
        let grant: PluginGrantInfo
        // The role that made the grant, by name.
        let grantor: String
    }

    // Removed. A column grant here also goes with a table revoke of its privilege, so it is granted back.
    var taken: [Held] = []
    // Left in place, since another role made them, so a revoke of one is refused.
    var kept: [Held] = []
    // Removed or kept depending on which of several roles PostgreSQL runs the revoke as, so a revoke that reaches one
    // is refused.
    var undecided: [Held] = []

    // What a review keeps: a read that differs in any list outdates the statements generated from this one. Names go
    // in as their bytes, since PostgreSQL keeps NFC and NFD spellings apart.
    var fingerprint: Data {
        var bytes: [UInt8] = []
        let marked = [(UInt8(ascii: "t"), taken), (UInt8(ascii: "k"), kept), (UInt8(ascii: "u"), undecided)]
        for (mark, grants) in marked {
            for fields in grants.map(Self.fields).sorted(by: { $0.lexicographicallyPrecedes($1) }) {
                bytes.append(mark)
                bytes += fields
            }
        }
        return Data(bytes)
    }

    // Each field ends in a zero byte, which no catalog name holds, so two grants never read as one.
    private static func fields(of held: Held) -> [UInt8] {
        let grant = held.grant
        let names: [String?] = switch grant.scope {
        case let .column(database, schema, table, column):
            [database, schema, table, column]
        case let .table(database, schema, table):
            [database, schema, table]
        case let .schema(database, schema):
            [database, schema]
        case let .database(database):
            [database]
        default:
            []
        }
        // The count keeps a schema grant apart from a table grant whose names run on from it.
        var bytes = Array(grant.privilege.utf8) + [0, grant.isGrantable ? 1 : 0, UInt8(names.count), 0]
            + Array(held.grantor.utf8) + [0]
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
