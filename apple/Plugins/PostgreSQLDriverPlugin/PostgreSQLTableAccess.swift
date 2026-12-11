//
//  PostgreSQLTableAccess.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore

// A relation's owner and privileges from `relacl` and `attacl`, read as ACL text rather than through aclexplode: the
// text keeps the items in the order the server holds them, which a dump must replay, and reads the same on 9.0.
// The statements follow pg_dump's buildACLCommands (src/bin/pg_dump/dumputils.c).
nonisolated enum PostgreSQLTableAccess {
    struct Item: Equatable {
        // Empty for PUBLIC.
        let grantee: String
        let grantor: String
        let privileges: [Character]
        let grantable: Set<Character>

        static func == (lhs: Item, rhs: Item) -> Bool {
            lhs.grantee == rhs.grantee && lhs.grantor == rhs.grantor
                && Set(lhs.privileges) == Set(rhs.privileges) && lhs.grantable == rhs.grantable
        }
    }

    struct Column: Equatable {
        let name: String
        let acl: [Item]
    }

    struct Relation: Equatable {
        // Qualified and quoted.
        let name: String
        let relkind: String
        let owner: String?
        // Nil while the relation keeps the default privileges, which the catalog stores as NULL.
        let acl: [Item]?
        var columns: [Column] = []
        // An identity column's sequence takes its table's owner with it, so pg_dump writes no owner for it.
        var isIdentitySequence = false

        var isSequence: Bool { relkind == "S" }
    }

    // The sequences the DDL creates before the table come last: OWNED BY needs a sequence owned by the table's owner.
    private static let sequenceDepth = 1_000_000

    // The relation and every partition its script creates, a foreign partition aside, then the sequences its column
    // defaults read and its identity columns' own sequences, each followed by the columns that carry privileges of
    // their own. An identity sequence's grants are pg_dump's for its SEQUENCE NAME, which the table DDL writes.
    static func query(schema: String, table: String) -> String {
        let below = PostgreSQLTableDDL.partitionRelations(schema: schema, table: table, scope: .below)
        let tableLiteral = PostgreSQLObjectQueries.quoteLiteral(table)
        let schemaLiteral = PostgreSQLObjectQueries.quoteLiteral(schema)
        return """
            \(below), rels AS (
                SELECT c.oid AS relid, 0 AS depth, false AS is_identity
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                WHERE c.relname = \(tableLiteral)
                  AND n.nspname = \(schemaLiteral)
                UNION ALL
                SELECT parts.relid, parts.depth, false
                FROM parts
                JOIN pg_catalog.pg_class c ON c.oid = parts.relid
                WHERE c.relkind IN ('r', 'p')
                UNION ALL
                SELECT DISTINCT seq.oid, \(sequenceDepth), false
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                JOIN pg_catalog.pg_attrdef ad ON ad.adrelid = c.oid
                JOIN pg_catalog.pg_depend dep ON dep.objid = ad.oid
                    AND \(PostgreSQLSequenceQueries.columnDefaultDependency(alias: "dep"))
                JOIN pg_catalog.pg_class seq ON seq.oid = dep.refobjid
                WHERE c.relname = \(tableLiteral)
                  AND n.nspname = \(schemaLiteral)
                  AND seq.relkind = 'S'
                  AND seq.relnamespace = c.relnamespace
                  AND NOT EXISTS (
                      SELECT 1 FROM pg_catalog.pg_depend own
                      WHERE own.classid = 'pg_catalog.pg_class'::pg_catalog.regclass
                        AND own.objid = seq.oid
                        AND own.refobjid = c.oid
                        AND own.deptype = 'i')
                UNION ALL
                SELECT seq.oid, \(sequenceDepth), true
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                JOIN pg_catalog.pg_depend dep
                    ON dep.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass
                    AND dep.refobjid = c.oid
                    AND dep.refobjsubid > 0
                    AND dep.classid = 'pg_catalog.pg_class'::pg_catalog.regclass
                    AND dep.deptype = 'i'
                JOIN pg_catalog.pg_class seq ON seq.oid = dep.objid
                WHERE c.relname = \(tableLiteral)
                  AND n.nspname = \(schemaLiteral)
                  AND seq.relkind = 'S'
            )
            SELECT rels.depth,
                   pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(c.relname),
                   c.relkind::text,
                   pg_catalog.pg_get_userbyid(c.relowner),
                   c.relacl::text,
                   NULL::text,
                   0,
                   rels.is_identity
            FROM rels
            JOIN pg_catalog.pg_class c ON c.oid = rels.relid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            UNION ALL
            SELECT rels.depth,
                   pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(c.relname),
                   c.relkind::text,
                   NULL::text,
                   a.attacl::text,
                   a.attname::text,
                   a.attnum::int,
                   rels.is_identity
            FROM rels
            JOIN pg_catalog.pg_class c ON c.oid = rels.relid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
            WHERE a.attacl IS NOT NULL
            ORDER BY 1, 2, 7
            """
    }

    // Rows from `query`: depth, relation, relkind, owner, ACL, column, attnum, whether it is an identity sequence.
    static func relations(from rows: [[String?]]) -> [Relation] {
        var relations: [Relation] = []
        for row in rows {
            guard row.count >= 7, let name = row[1], let relkind = row[2] else { continue }
            if let column = row[5] {
                guard let index = relations.lastIndex(where: { $0.name == name }),
                      let acl = parseACL(row[4]) else { continue }
                relations[index].columns.append(Column(name: column, acl: acl))
            } else {
                var relation = Relation(name: name, relkind: relkind, owner: row[3], acl: parseACL(row[4]))
                relation.isIdentitySequence = row.count > 7 && PostgreSQLCatalogBoolean.isTrue(row[7])
                relations.append(relation)
            }
        }
        return relations
    }

    // MARK: - ACL text

    static func parseACL(_ text: String?) -> [Item]? {
        guard let text else { return nil }
        return PostgreSQLTextArray.values(text).compactMap(parseItem)
    }

    // `grantee=privileges/grantor`, each name quoted the way the server's putid() quotes it.
    static func parseItem(_ text: String) -> Item? {
        let characters = Array(text)
        var index = 0
        let grantee = readName(characters, at: &index, stopAt: "=")
        guard index < characters.count, characters[index] == "=" else { return nil }
        index += 1
        var privileges: [Character] = []
        var grantable: Set<Character> = []
        while index < characters.count, characters[index] != "/" {
            let letter = characters[index]
            privileges.append(letter)
            if index + 1 < characters.count, characters[index + 1] == "*" {
                grantable.insert(letter)
                index += 1
            }
            index += 1
        }
        guard index < characters.count else { return nil }
        index += 1
        let grantor = readName(characters, at: &index, stopAt: nil)
        guard index == characters.count, !grantor.isEmpty else { return nil }
        return Item(grantee: grantee, grantor: grantor, privileges: privileges, grantable: grantable)
    }

    private static func readName(_ characters: [Character], at index: inout Int, stopAt stop: Character?) -> String {
        var name = ""
        while index < characters.count, characters[index] != stop {
            guard characters[index] == "\"" else {
                name.append(characters[index])
                index += 1
                continue
            }
            index += 1
            while index < characters.count {
                if characters[index] == "\"" {
                    guard index + 1 < characters.count, characters[index + 1] == "\"" else { break }
                    index += 1
                }
                name.append(characters[index])
                index += 1
            }
            index += 1
        }
        return name
    }

    // MARK: - Privileges

    struct Privilege {
        let letter: Character
        let keyword: String
    }

    // pg_dump's order, which is what its GRANT lists follow.
    private static let tableOrder: [Privilege] = [
        Privilege(letter: "r", keyword: "SELECT"),
        Privilege(letter: "a", keyword: "INSERT"),
        Privilege(letter: "x", keyword: "REFERENCES"),
        Privilege(letter: "d", keyword: "DELETE"),
        Privilege(letter: "t", keyword: "TRIGGER"),
        Privilege(letter: "D", keyword: "TRUNCATE"),
        Privilege(letter: "m", keyword: "MAINTAIN"),
        Privilege(letter: "w", keyword: "UPDATE")
    ]

    private static let sequenceOrder: [Privilege] = [
        Privilege(letter: "r", keyword: "SELECT"),
        Privilege(letter: "U", keyword: "USAGE"),
        Privilege(letter: "w", keyword: "UPDATE")
    ]

    private static let columnLetters: Set<Character> = ["r", "a", "x", "w"]

    // Users & Roles lists them in this order, so the two read alike.
    private static let displayOrder: [Character] = ["U", "r", "a", "w", "d", "D", "x", "t", "m"]

    // MAINTAIN is PostgreSQL 17.
    static func allPrivileges(of relation: Relation, column: Bool, capabilities: PostgreSQLCapabilities) -> [Privilege] {
        if relation.isSequence { return sequenceOrder }
        return tableOrder.filter { privilege in
            if column { return columnLetters.contains(privilege.letter) }
            return privilege.letter != "m" || capabilities.hasMaintainPrivilege
        }
    }

    // What the catalog's NULL stands for: the owner holds every privilege, granted by itself.
    static func defaultACL(of relation: Relation, capabilities: PostgreSQLCapabilities) -> [Item] {
        guard let owner = relation.owner else { return [] }
        let letters = allPrivileges(of: relation, column: false, capabilities: capabilities).map(\.letter)
        return [Item(grantee: owner, grantor: owner, privileges: letters, grantable: [])]
    }

    // The relation's own grants and its columns', the owner's implicit grant option shown as the docs describe it.
    static func privileges(of relation: Relation, capabilities: PostgreSQLCapabilities) -> [PluginTablePrivilege] {
        let tableItems = relation.acl ?? defaultACL(of: relation, capabilities: capabilities)
        var result = tableItems.flatMap { privileges(of: $0, column: nil, owner: relation.owner, relation: relation) }
        for column in relation.columns {
            result += column.acl.flatMap { privileges(of: $0, column: column.name, owner: relation.owner, relation: relation) }
        }
        return result
    }

    private static func privileges(
        of item: Item,
        column: String?,
        owner: String?,
        relation: Relation
    ) -> [PluginTablePrivilege] {
        let keywords = Dictionary(
            (relation.isSequence ? sequenceOrder : tableOrder).map { ($0.letter, $0.keyword) },
            uniquingKeysWith: { first, _ in first }
        )
        let isOwnersOwn = column == nil && owner != nil && item.grantee == owner && item.grantor == owner
        let grantee = item.grantee.isEmpty ? nil : item.grantee
        // Predefined roles start with pg_ and Users & Roles does not list them.
        let principal = grantee.flatMap { $0.hasPrefix("pg_") ? nil : PluginPrincipalRef(name: $0) }
        let ordered = item.privileges.sorted {
            (displayOrder.firstIndex(of: $0) ?? displayOrder.count) < (displayOrder.firstIndex(of: $1) ?? displayOrder.count)
        }
        return ordered.compactMap { letter in
            guard let keyword = keywords[letter] else { return nil }
            return PluginTablePrivilege(
                grantee: grantee,
                grantor: item.grantor,
                privilege: keyword,
                isGrantable: isOwnersOwn || item.grantable.contains(letter),
                column: column,
                principal: principal
            )
        }
    }

    // MARK: - Statements

    static func ownerKeyword(relkind: String) -> String? {
        switch relkind {
        case "r", "p": "TABLE"
        case "v": "VIEW"
        case "m": "MATERIALIZED VIEW"
        case "f": "FOREIGN TABLE"
        case "S": "SEQUENCE"
        default: nil
        }
    }

    static func statements(for relations: [Relation], capabilities: PostgreSQLCapabilities) -> PluginTableAccessDDL {
        var ownership: [String] = []
        var privileges: [String] = []
        for relation in relations {
            if let owner = relation.owner, !relation.isIdentitySequence, let keyword = ownerKeyword(relkind: relation.relkind) {
                ownership.append("ALTER \(keyword) \(relation.name) OWNER TO \(quote(owner));")
            }
            if let acl = relation.acl {
                privileges += aclStatements(
                    acl: acl,
                    base: defaultACL(of: relation, capabilities: capabilities),
                    relation: relation,
                    column: nil,
                    capabilities: capabilities
                )
            }
            for column in relation.columns {
                privileges += aclStatements(
                    acl: column.acl, base: [], relation: relation, column: column.name, capabilities: capabilities
                )
            }
        }
        return PluginTableAccessDDL(ownership: ownership, privileges: privileges)
    }

    // REVOKE what the default gives and the relation lacks, then GRANT what it has beyond that, the owner's own
    // first; a grant from another role runs as that role, as pg_dump writes it.
    private static func aclStatements(
        acl: [Item],
        base: [Item],
        relation: Relation,
        column: String?,
        capabilities: PostgreSQLCapabilities
    ) -> [String] {
        let target = "ON \(relation.isSequence ? "SEQUENCE" : "TABLE") \(relation.name)"
        let all = allPrivileges(of: relation, column: column != nil, capabilities: capabilities)
        let subname = column.map { "(\(quote($0)))" } ?? ""
        var first: [String] = []
        var second: [String] = []

        for item in base where !acl.contains(item) {
            let list = privilegeList(item.privileges, grantable: nil, all: all, subname: subname)
            guard !list.isEmpty else { continue }
            first.append("REVOKE \(list) \(target) FROM \(granteeName(item.grantee));")
        }

        for item in acl where !base.contains(item) {
            let plain = privilegeList(item.privileges, grantable: false, all: all, subname: subname, of: item)
            let withOption = privilegeList(item.privileges, grantable: true, all: all, subname: subname, of: item)
            guard !plain.isEmpty || !withOption.isEmpty else { continue }
            let isOwnersOwn = item.grantee == relation.owner && item.grantor == relation.owner
            let runsAsGrantor = relation.owner != item.grantor
            var block: [String] = []
            if runsAsGrantor { block.append("SET SESSION AUTHORIZATION \(quote(item.grantor));") }
            if !plain.isEmpty {
                block.append("GRANT \(plain) \(target) TO \(granteeName(item.grantee));")
            }
            if !withOption.isEmpty {
                block.append("GRANT \(withOption) \(target) TO \(granteeName(item.grantee)) WITH GRANT OPTION;")
            }
            if runsAsGrantor { block.append("RESET SESSION AUTHORIZATION;") }
            if isOwnersOwn {
                first += block
            } else {
                second += block
            }
        }
        return first + second
    }

    // `grantable` nil lists every privilege the item holds, for a REVOKE; true or false lists those with or without
    // the grant option. ALL when the item holds every privilege of the kind and all of them the same way.
    private static func privilegeList(
        _ letters: [Character],
        grantable: Bool?,
        all: [Privilege],
        subname: String,
        of item: Item? = nil
    ) -> String {
        let held = Set(letters)
        let chosen = all.filter { privilege in
            guard held.contains(privilege.letter) else { return false }
            guard let grantable, let item else { return true }
            return item.grantable.contains(privilege.letter) == grantable
        }
        guard !chosen.isEmpty else { return "" }
        if chosen.count == all.count { return "ALL\(subname)" }
        return chosen.map { $0.keyword + subname }.joined(separator: ",")
    }

    private static func granteeName(_ grantee: String) -> String {
        grantee.isEmpty ? "PUBLIC" : quote(grantee)
    }

    private static func quote(_ name: String) -> String {
        PostgreSQLObjectQueries.quoteIdentifier(name)
    }
}
