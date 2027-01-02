//
//  CatalogVisibilityReader.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

// Asks a server what the connected login may see, one function per engine.
internal struct CatalogVisibilityReader {
    internal typealias Run = (String) async throws -> [[String?]]

    private static let logger = Logger(subsystem: "com.TablePro", category: "CatalogVisibility")

    internal let databaseType: DatabaseType
    internal let database: String
    internal let schema: String?
    internal let literal: (String) -> String
    internal let quote: (String) -> String
    internal let run: Run

    // A question the server didn't answer counts as a login that sees only part.
    internal func read(tables: [String]) async throws -> CatalogVisibility {
        do {
            return try await ask(tables: tables)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            try Task.checkCancellation()
            Self.logger.warning("Visibility read failed: \(error.publicLogShape, privacy: .public)")
            return .unanswered
        }
    }

    private func ask(tables: [String]) async throws -> CatalogVisibility {
        switch databaseType {
        // No logins with rights of their own.
        case .sqlite, .duckdb, .libsql, .turso, .cloudflareD1, .pglite: return .whole
        case .mysql, .mariadb, .tidb, .oceanbase: return try await mysql(tables: tables)
        case .postgresql, .kingbasees: return try await postgresql()
        case .cockroachdb: return try await cockroachdb()
        case .mssql: return try await sqlServer()
        case .oracle: return try await oracle()
        case .clickhouse: return try await clickhouse(tables: tables)
        default: return .unknown
        }
    }

    // MARK: - MySQL, MariaDB

    // A right on the whole database lists every table. A right on single columns lists only those columns.
    private func mysql(tables: [String]) async throws -> CatalogVisibility {
        let lines = try await run("SHOW GRANTS").compactMap { $0.first ?? nil }
        var grants = MySQLGrants(lines: lines, database: schema ?? database, foldsNames: false)
        if !grants.reads(in: grants.onDatabase) {
            // Anything but 0 stores a grant's names in lower case.
            let setting = try await run("SELECT @@lower_case_table_names").first?.first ?? nil
            if let setting, setting != "0" {
                grants = MySQLGrants(lines: lines, database: schema ?? database, foldsNames: true)
            }
        }
        let readsDatabase = grants.reads(in: grants.onDatabase)
        return CatalogVisibility(
            tables: readsDatabase ? .whole : .partial,
            // Measured on MySQL 8.4 and MariaDB 11.4: SELECT shows a routine only as a global right.
            routines: grants.holds(anyOf: ["EXECUTE", "ALTER ROUTINE", "CREATE ROUTINE"], in: grants.onDatabase)
                || grants.reads(in: grants.onServer) ? .whole : .partial,
            triggers: grants.holds(anyOf: ["TRIGGER"], in: grants.onDatabase) ? .whole : .partial,
            partlyShown: .tables(readsDatabase ? [] : Set(tables.filter { !grants.readsTable($0) }.map { CatalogName($0) }))
        )
    }

    // MARK: - PostgreSQL

    // The row tests of information_schema.tables and .columns, which the driver's lists follow. Routines and triggers
    // come from pg_catalog, which hides nothing.
    private func postgresql() async throws -> CatalogVisibility {
        let owned = "pg_catalog.pg_has_role(c.relowner, 'USAGE')"
        let listed = """
            (\(owned)
             OR pg_catalog.has_table_privilege(c.oid, 'SELECT, INSERT, UPDATE, DELETE, TRUNCATE, REFERENCES, TRIGGER')
             OR pg_catalog.has_any_column_privilege(c.oid, 'SELECT, INSERT, UPDATE, REFERENCES'))
            """
        let rows = try await run("""
            SELECT c.relname, CASE WHEN \(listed) THEN 1 ELSE 0 END
            FROM pg_catalog.pg_class c
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = \(schema.map(literal) ?? "pg_catalog.current_schema()")
              AND c.relkind IN ('r', 'p', 'v', 'm', 'f')
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.pg_inherits i
                  JOIN pg_catalog.pg_class parent ON parent.oid = i.inhparent
                  WHERE i.inhrelid = c.oid AND parent.relkind = 'p')
              AND (NOT \(listed) OR (c.relkind IN ('r', 'p', 'f') AND NOT \(owned) AND EXISTS (
                  SELECT 1 FROM pg_catalog.pg_attribute a
                  WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
                    AND NOT pg_catalog.has_column_privilege(c.oid, a.attnum, 'SELECT, INSERT, UPDATE, REFERENCES'))))
            """)
        let partly = rows.filter { $0[safe: 1] == "1" }.compactMap { $0.first ?? nil }
        return CatalogVisibility(
            tables: partly.count == rows.count ? .whole : .partial,
            routines: .whole,
            triggers: .whole,
            partlyShown: .tables(Set(partly.map { CatalogName($0) }))
        )
    }

    // pg_catalog hides a table the login has no right on, and shows the others whole (measured on 24.3). Only an admin
    // is known to have a right on each.
    private func cockroachdb() async throws -> CatalogVisibility {
        let rows = try await run("SELECT CASE WHEN pg_catalog.pg_has_role(current_user, 'admin', 'MEMBER') THEN 1 ELSE 0 END")
        let extent: CatalogVisibility.Extent = rows.first?.first == "1" ? .whole : .partial
        return CatalogVisibility(tables: extent, routines: extent, triggers: extent, partlyShown: .tables([]))
    }

    // MARK: - SQL Server

    // SELECT shows a table and its columns. The text of a default, check, filter or computed column takes VIEW
    // DEFINITION or ALTER, which db_ddladmin has on a schema.
    private func sqlServer() async throws -> CatalogVisibility {
        let schemaName = schema.map(literal) ?? "SCHEMA_NAME()"
        func granted(_ permissions: [String], unlessDenied types: String) -> String {
            let held = permissions.flatMap { permission in
                ["HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', '\(permission)') = 1",
                 "HAS_PERMS_BY_NAME(QUOTENAME(\(schemaName)), 'SCHEMA', '\(permission)') = 1"]
            }
            return """
                CASE WHEN (\(held.joined(separator: " OR ")))
                      AND NOT EXISTS (
                          SELECT 1 FROM sys.database_permissions d
                          WHERE d.state = 'D' AND d.type IN (\(types))
                            AND d.grantee_principal_id IN (SELECT t.principal_id FROM sys.user_token t))
                     THEN 1 ELSE 0 END
                """
        }
        let rights = try await run(
            "SELECT \(granted(["VIEW DEFINITION", "ALTER"], unlessDenied: "'VW', 'CL', 'AL'")), "
                + granted(["SELECT"], unlessDenied: "'VW', 'CL', 'SL'")
        ).first ?? []
        let seesDefinitions = rights.first == "1"
        let partly = try await run("""
            SELECT o.name FROM sys.tables o
            WHERE o.schema_id = SCHEMA_ID(\(schemaName)) AND (
                EXISTS (SELECT 1 FROM sys.columns c
                        LEFT JOIN sys.default_constraints d ON d.object_id = c.default_object_id
                        WHERE c.object_id = o.object_id AND c.default_object_id <> 0 AND d.definition IS NULL
                          AND NOT EXISTS (SELECT 1 FROM sys.objects b
                                          WHERE b.object_id = c.default_object_id AND b.parent_object_id = 0))
                OR EXISTS (SELECT 1 FROM sys.columns c
                           LEFT JOIN sys.computed_columns p ON p.object_id = c.object_id AND p.column_id = c.column_id
                           WHERE c.object_id = o.object_id AND c.is_computed = 1 AND p.definition IS NULL)
                OR EXISTS (SELECT 1 FROM sys.check_constraints k
                           WHERE k.parent_object_id = o.object_id AND k.definition IS NULL)
                OR EXISTS (SELECT 1 FROM sys.indexes i
                           WHERE i.object_id = o.object_id AND i.has_filter = 1 AND i.filter_definition IS NULL)
                OR EXISTS (SELECT 1 FROM sys.foreign_keys f
                           WHERE f.parent_object_id = o.object_id
                             AND NOT EXISTS (SELECT 1 FROM sys.objects r WHERE r.object_id = f.referenced_object_id)))
            """).compactMap { $0.first ?? nil }
        return CatalogVisibility(
            tables: seesDefinitions || rights[safe: 1] == "1" ? .whole : .partial,
            routines: seesDefinitions ? .whole : .partial,
            triggers: seesDefinitions ? .whole : .partial,
            partlyShown: .tables(Set(partly.map { CatalogName($0) }))
        )
    }

    // MARK: - Oracle

    // ALL_* views show an owner everything and others what they have a right on. A table is shown whole, except that a
    // key to a table the login can't see has no row for the key it points at. Measured on 23ai.
    private func oracle() async throws -> CatalogVisibility {
        let owner = schema.map(literal) ?? "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')"
        func sees(_ privileges: String) -> String {
            """
            CASE WHEN USER = \(owner)
                   OR EXISTS (SELECT 1 FROM session_privs p WHERE p.privilege IN (\(privileges)))
                 THEN 1 ELSE 0 END
            """
        }
        let rights = try await run(
            "SELECT \(sees("'SELECT ANY TABLE', 'READ ANY TABLE'")), \(sees("'EXECUTE ANY PROCEDURE'")), "
                + "\(sees("'CREATE ANY TRIGGER', 'ALTER ANY TRIGGER'")) FROM DUAL"
        ).first ?? []
        let extents = (0 ..< 3).map { rights[safe: $0] == "1" ? CatalogVisibility.Extent.whole : .partial }
        let partly = extents[0] == .whole ? [] : try await run("""
            SELECT DISTINCT f.table_name FROM all_constraints f
            WHERE f.constraint_type = 'R' AND f.owner = \(owner)
              AND NOT EXISTS (SELECT 1 FROM all_constraints r
                              WHERE r.owner = f.r_owner AND r.constraint_name = f.r_constraint_name)
            """).compactMap { $0.first ?? nil }
        return CatalogVisibility(
            tables: extents[0], routines: extents[1], triggers: extents[2],
            partlyShown: .tables(Set(partly.map { CatalogName($0) }))
        )
    }

    // MARK: - ClickHouse

    // Needs SHOW COLUMNS on the whole table, which a right on single columns doesn't give (measured on 25.3).
    private func clickhouse(tables: [String]) async throws -> CatalogVisibility {
        var partly: Set<CatalogName> = []
        for table in tables {
            do {
                _ = try await run("SHOW CREATE TABLE \(quote(schema ?? database)).\(quote(table))")
            } catch {
                try Task.checkCancellation()
                partly.insert(CatalogName(table))
            }
        }
        return CatalogVisibility(tables: .unknown, routines: .unknown, triggers: .unknown, partlyShown: .tables(partly))
    }
}

// The rights SHOW GRANTS names for one database. The rights of active roles are among its lines.
internal struct MySQLGrants {
    internal private(set) var onServer: Set<String> = []
    internal private(set) var onDatabase: Set<String> = []
    private var onTables: [String: Set<String>] = [:]
    private let foldsNames: Bool

    internal init(lines: [String], database: String, foldsNames: Bool) {
        self.foldsNames = foldsNames
        let wanted = foldsNames ? database.lowercased() : database
        for line in lines {
            guard let grant = Self.parse(line) else {
                // A REVOKE this doesn't understand may take back anything.
                guard line.hasPrefix("REVOKE ") else { continue }
                clear()
                return
            }
            // `_` and `%` are wildcards in a database's name unless they are escaped, and are not in a table's grant.
            let raw = grant.table == nil
                ? grant.database?
                    .replacingOccurrences(of: "\\_", with: "_", options: .literal)
                    .replacingOccurrences(of: "\\%", with: "%", options: .literal)
                : grant.database
            let name = foldsNames ? raw?.lowercased() : raw
            guard name == nil || CatalogName.same(name ?? "", wanted) else { continue }
            if grant.isRevoke {
                clear()
                return
            }
            if let table = grant.table {
                onTables[foldsNames ? table.lowercased() : table, default: []].formUnion(grant.privileges)
            } else {
                if name == nil { onServer.formUnion(grant.privileges) }
                onDatabase.formUnion(grant.privileges)
            }
        }
    }

    private mutating func clear() {
        onServer = []
        onDatabase = []
        onTables = [:]
    }

    internal func holds(anyOf wanted: Set<String>, in privileges: Set<String>) -> Bool {
        !privileges.isDisjoint(with: wanted.union(["ALL", "ALL PRIVILEGES"]))
    }

    internal func reads(in privileges: Set<String>) -> Bool {
        holds(anyOf: ["SELECT"], in: privileges)
    }

    internal func readsTable(_ table: String) -> Bool {
        reads(in: onDatabase) || reads(in: onTables[foldsNames ? table.lowercased() : table] ?? [])
    }

    private struct Line {
        let isRevoke: Bool
        let privileges: Set<String>
        // Nil is every database.
        let database: String?
        let table: String?
    }

    // `GRANT SELECT, INSERT (`id`) ON `shop`.`child` TO ...`. A right with a column list is none on the table.
    private static func parse(_ line: String) -> Line? {
        let isRevoke = line.hasPrefix("REVOKE ")
        guard isRevoke || line.hasPrefix("GRANT "), let on = line.range(of: " ON ") else { return nil }
        let privileges = line[..<on.lowerBound].drop { $0 != " " }.dropFirst().components(separatedBy: ", ")
        var rest = line[on.upperBound...]
        guard let database = name(from: &rest), rest.first == "." else { return nil }
        rest = rest.dropFirst()
        guard let table = name(from: &rest), rest.hasPrefix(isRevoke ? " FROM " : " TO ") else { return nil }
        return Line(isRevoke: isRevoke, privileges: Set(privileges), database: database, table: table)
    }

    // The inner nil is `*`, the outer one text that is no name.
    private static func name(from text: inout Substring) -> String?? {
        guard let first = text.first else { return nil }
        text = text.dropFirst()
        if first == "*" { return .some(nil) }
        guard first == "`" || first == "\"" else { return nil }
        var name = ""
        while let character = text.first {
            text = text.dropFirst()
            guard character == first else {
                name.append(character)
                continue
            }
            guard text.first == first else { return name }
            name.append(character)
            text = text.dropFirst()
        }
        return nil
    }
}
