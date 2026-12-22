//
//  PostgreSQLPrincipalQueries.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore

nonisolated enum PostgreSQLRoleAttribute: String, CaseIterable {
    case superuser = "SUPERUSER"
    case createdb = "CREATEDB"
    case createrole = "CREATEROLE"
    case replication = "REPLICATION"
    case bypassrls = "BYPASSRLS"
    case inherit = "INHERIT"

    var label: String {
        switch self {
        case .superuser: "Superuser"
        case .createdb: "Create databases"
        case .createrole: "Create roles"
        case .replication: "Replication"
        case .bypassrls: "Bypass row level security"
        case .inherit: "Inherit privileges"
        }
    }

    var catalogColumn: String {
        switch self {
        case .superuser: "rolsuper"
        case .createdb: "rolcreatedb"
        case .createrole: "rolcreaterole"
        case .replication: "rolreplication"
        case .bypassrls: "rolbypassrls"
        case .inherit: "rolinherit"
        }
    }

    var negatedKeyword: String { "NO\(rawValue)" }

    func keyword(isEnabled: Bool) -> String {
        isEnabled ? rawValue : negatedKeyword
    }
}

nonisolated enum PostgreSQLPrincipalQueries {
    private static let data = PluginPrivilegeCategoryKey.data
    private static let structure = PluginPrivilegeCategoryKey.structure
    private static let administration = PluginPrivilegeCategoryKey.administration

    static let databasePrivileges = [
        PluginPrivilegeDescriptor(name: "CONNECT", label: "Connect", category: administration),
        PluginPrivilegeDescriptor(name: "CREATE", label: "Create", category: structure),
        PluginPrivilegeDescriptor(name: "TEMPORARY", label: "Temporary tables", category: structure)
    ]

    static let schemaPrivileges = [
        PluginPrivilegeDescriptor(name: "USAGE", label: "Usage", category: administration),
        PluginPrivilegeDescriptor(name: "CREATE", label: "Create", category: structure)
    ]

    static let tablePrivileges = [
        PluginPrivilegeDescriptor(name: "SELECT", label: "Select", category: data),
        PluginPrivilegeDescriptor(name: "INSERT", label: "Insert", category: data),
        PluginPrivilegeDescriptor(name: "UPDATE", label: "Update", category: data),
        PluginPrivilegeDescriptor(name: "DELETE", label: "Delete", category: data),
        PluginPrivilegeDescriptor(name: "TRUNCATE", label: "Truncate", category: structure),
        PluginPrivilegeDescriptor(name: "REFERENCES", label: "References", category: structure),
        PluginPrivilegeDescriptor(name: "TRIGGER", label: "Trigger", category: structure)
    ]

    static func tablePrivileges(capabilities: PostgreSQLCapabilities) -> [PluginPrivilegeDescriptor] {
        guard capabilities.hasMaintainPrivilege else { return tablePrivileges }
        return tablePrivileges + [PluginPrivilegeDescriptor(name: "MAINTAIN", label: "Maintain", category: administration)]
    }

    static let columnPrivileges = [
        PluginPrivilegeDescriptor(name: "SELECT", label: "Select", category: data),
        PluginPrivilegeDescriptor(name: "INSERT", label: "Insert", category: data),
        PluginPrivilegeDescriptor(name: "UPDATE", label: "Update", category: data),
        PluginPrivilegeDescriptor(name: "REFERENCES", label: "References", category: structure)
    ]

    /// The wildcards are wrapped around the pattern before it is quoted, because an `E` prefix
    /// cannot be spliced into the middle of a literal: `ILIKE '%' || E'…' || '%'` would be the only
    /// alternative, and one literal is simpler to read.
    ///
    /// LIKE metacharacters in the typed pattern are deliberately left alone and remain a separate
    /// defect: a typed `%` still matches anything, and a typed backslash still acts as LIKE's own
    /// escape. Quoting fixes which statement runs, not what the pattern means.
    static func searchObjects(pattern: String, limit: Int) -> String {
        """
        SELECT n.nspname, c.relname
        FROM pg_class c
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE c.relkind IN ('r', 'v', 'm', 'p', 'f')
          AND n.nspname NOT IN ('pg_catalog', 'information_schema')
          AND c.relname ILIKE \(PostgreSQLObjectQueries.quoteLiteral("%\(pattern)%"))
        ORDER BY n.nspname, c.relname
        LIMIT \(max(1, limit))
        """
    }

    static let schemas = """
        SELECT n.nspname
        FROM pg_namespace n
        WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
          AND n.nspname NOT LIKE 'pg!_%' ESCAPE '!'
        ORDER BY n.nspname
        """

    static func tables(schema: String) -> String {
        """
        SELECT c.relname
        FROM pg_class c
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
          AND c.relkind IN ('r', 'v', 'm', 'p', 'f')
        ORDER BY c.relname
        """
    }

    static func columns(schema: String, table: String) -> String {
        """
        SELECT a.attname
        FROM pg_attribute a
        JOIN pg_class c ON c.oid = a.attrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
          AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
          AND a.attnum > 0
          AND NOT a.attisdropped
        ORDER BY a.attnum
        """
    }

    static func principals(includeBypassRLS: Bool) -> String {
        let bypassColumn = includeBypassRLS ? "r.rolbypassrls" : "false AS rolbypassrls"
        return """
            SELECT r.rolname,
                   r.rolcanlogin,
                   r.rolsuper,
                   r.rolcreatedb,
                   r.rolcreaterole,
                   r.rolreplication,
                   \(bypassColumn),
                   r.rolinherit,
                   r.rolconnlimit,
                   pg_catalog.shobj_description(r.oid, 'pg_authid')
            FROM pg_roles r
            WHERE r.rolname NOT LIKE 'pg!_%' ESCAPE '!'
            ORDER BY r.rolname
            """
    }

    static let memberships = """
        SELECT member.rolname, grantedRole.rolname
        FROM pg_auth_members m
        JOIN pg_roles member ON member.oid = m.member
        JOIN pg_roles grantedRole ON grantedRole.oid = m.roleid
        ORDER BY member.rolname, grantedRole.rolname
        """

    // Each grant read carries, after its own columns, what a REVOKE of that one privilege from this session does to it: `taken`, `kept`
    // or `undecided`. PostgreSQL runs a revoke on each object (for a table revoke, on each column too) as one grantor
    // (acl.c, select_best_grantor): the owner for the owner and a superuser, else the first role in the session's
    // inherited memberships, itself first, that owns the object or holds every privilege the statement names WITH GRANT
    // OPTION there, else the session's role with no option, which removes nothing. Only the grants that grantor made go,
    // silently. Which of several such roles comes first depends on the order the server walks memberships in, so a
    // grant one of them made is `undecided`. The verdict is for a statement naming one privilege. The grantor's name
    // comes last. Only the owner and the roles holding the option there can be that role, so only they are weighed.
    // Keep apple/scripts/probes/postgres-revoke-grantor.sh in step.
    private static func withRevokeFate(
        columns: String,
        objects: String,
        owner: String,
        options: String,
        role: String,
        orderBy: String
    ) -> String {
        """
        SELECT \(columns),
               CASE
                   WHEN s.session_is_super OR s.session_role = s.\(owner) THEN
                       CASE WHEN (s.acl).grantor = s.\(owner) THEN 'taken' ELSE 'kept' END
                   WHEN s.session_role = ANY (s.pickers) THEN
                       CASE WHEN (s.acl).grantor = s.session_role THEN 'taken' ELSE 'kept' END
                   WHEN NOT COALESCE((s.acl).grantor = ANY (s.pickers), false) THEN 'kept'
                   WHEN pg_catalog.array_length(s.pickers, 1) = 1 THEN 'taken'
                   ELSE 'undecided'
               END,
               pg_catalog.pg_get_userbyid((s.acl).grantor)
        FROM (
            SELECT o.*, me.oid AS session_role, me.rolsuper AS session_is_super,
                   (SELECT pg_catalog.array_agg(c.role)
                    FROM (
                        SELECT o.\(owner) AS role
                        UNION
                        SELECT item.grantee
                        FROM pg_catalog.aclexplode(\(options)) item
                        WHERE item.privilege_type = (o.acl).privilege_type AND item.is_grantable AND item.grantee <> 0
                    ) c
                    WHERE pg_catalog.pg_has_role(me.oid, c.role, 'USAGE')) AS pickers
            FROM (
        \(objects)
            ) o
            CROSS JOIN (SELECT r.oid, r.rolsuper FROM pg_catalog.pg_roles r WHERE r.rolname = current_user) me
        ) s
        JOIN pg_roles r ON r.oid = (s.acl).grantee
        WHERE r.rolname = \(PostgreSQLObjectQueries.quoteLiteral(role))
        ORDER BY \(orderBy)
        """
    }

    static func databaseGrants(role: String) -> String {
        withRevokeFate(
            columns: "s.datname, (s.acl).privilege_type, (s.acl).is_grantable",
            objects: """
                    SELECT d.datname, d.datdba, d.datacl, pg_catalog.aclexplode(d.datacl) AS acl
                    FROM pg_database d
                    WHERE d.datacl IS NOT NULL
                      AND NOT d.datistemplate
                """,
            owner: "datdba",
            options: "o.datacl",
            role: role,
            orderBy: "s.datname, (s.acl).privilege_type"
        )
    }

    static func schemaGrants(role: String) -> String {
        withRevokeFate(
            columns: "s.nspname, (s.acl).privilege_type, (s.acl).is_grantable",
            objects: """
                    SELECT n.nspname, n.nspowner, n.nspacl, pg_catalog.aclexplode(n.nspacl) AS acl
                    FROM pg_namespace n
                    WHERE n.nspacl IS NOT NULL
                      AND n.nspname NOT IN ('pg_catalog', 'information_schema')
                """,
            owner: "nspowner",
            options: "o.nspacl",
            role: role,
            orderBy: "s.nspname, (s.acl).privilege_type"
        )
    }

    static func tableGrants(role: String) -> String {
        withRevokeFate(
            columns: "s.nspname, s.relname, (s.acl).privilege_type, (s.acl).is_grantable",
            objects: """
                    SELECT n.nspname, c.relname, c.relowner, c.relacl, pg_catalog.aclexplode(c.relacl) AS acl
                    FROM pg_class c
                    JOIN pg_namespace n ON n.oid = c.relnamespace
                    WHERE c.relacl IS NOT NULL
                      AND c.relkind IN ('r', 'v', 'm', 'p', 'f')
                      AND n.nspname NOT IN ('pg_catalog', 'information_schema')
                """,
            owner: "relowner",
            options: "o.relacl",
            role: role,
            orderBy: "s.nspname, s.relname, (s.acl).privilege_type"
        )
    }

    // A table revoke reaches the column grants of its privilege too, its grantor picked from the table's options and
    // the column's together.
    static func columnGrants(role: String) -> String {
        withRevokeFate(
            columns: "s.nspname, s.relname, s.attname, (s.acl).privilege_type, (s.acl).is_grantable",
            objects: """
                    SELECT n.nspname, c.relname, c.relowner, c.relacl, a.attname, a.attacl,
                           pg_catalog.aclexplode(a.attacl) AS acl
                    FROM pg_attribute a
                    JOIN pg_class c ON c.oid = a.attrelid
                    JOIN pg_namespace n ON n.oid = c.relnamespace
                    WHERE a.attacl IS NOT NULL
                      AND a.attnum > 0
                      AND NOT a.attisdropped
                      AND n.nspname NOT IN ('pg_catalog', 'information_schema')
                """,
            owner: "relowner",
            options: "pg_catalog.array_cat(o.relacl, o.attacl)",
            role: role,
            orderBy: "s.nspname, s.relname, s.attname, (s.acl).privilege_type"
        )
    }

    static func ownsObjects(role: String) -> String {
        """
        SELECT EXISTS (
            SELECT 1
            FROM pg_shdepend s
            JOIN pg_roles r ON r.oid = s.refobjid
            WHERE r.rolname = \(PostgreSQLObjectQueries.quoteLiteral(role))
              AND s.deptype IN ('o', 'a')
        )
        """
    }

    static let currentPrincipal = "SELECT current_user"
    static let currentDatabase = "SELECT pg_catalog.current_database()"
}
