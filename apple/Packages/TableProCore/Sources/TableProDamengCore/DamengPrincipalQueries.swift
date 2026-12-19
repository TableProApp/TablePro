import Foundation

// DM 8.1 has no ROLE_ROLE_PRIVS, ROLE_SYS_PRIVS or SYSTEM_PRIVILEGE_MAP. An account without the DBA role gets -5504 on
// every DBA_ view and reads USER_ and ALL_ views, which show only its own roles and system privileges (measured).
public enum DamengDictionaryAccess: Sendable, Equatable {
    case dba
    case session
}

// Every value goes as a bind, so a name needs no literal escaping under either BACKSLASH_ESCAPE mode.
public struct DamengPrincipalQuery: Sendable, Equatable {
    public let sql: String
    public let parameters: [String]

    public init(_ sql: String, parameters: [String] = []) {
        self.sql = sql
        self.parameters = parameters
    }
}

public struct DamengPrincipalRow: Sendable, Equatable {
    public let name: String
    public let isLocked: Bool

    public init(name: String, isLocked: Bool) {
        self.name = name
        self.isLocked = isLocked
    }
}

public struct DamengRoleGrantRow: Sendable, Equatable {
    public let grantee: String
    public let role: String

    public init(grantee: String, role: String) {
        self.grantee = grantee
        self.role = role
    }
}

// The accounts and roles the server creates with the database (measured on 8.1.3). SYSDBO is the fourth preset
// administrator of a build with four-way separation of duties.
public enum DamengBuiltInPrincipals {
    public static let users: Set<String> = ["SYS", "SYSDBA", "SYSAUDITOR", "SYSSSO", "SYSDBO"]

    public static let roles: Set<String> = [
        "DBA", "RESOURCE", "PUBLIC", "SOI", "SVI", "VTI", "SYS_ADMIN",
        "DB_AUDIT_ADMIN", "DB_AUDIT_OPER", "DB_AUDIT_PUBLIC", "DB_AUDIT_SOI", "DB_AUDIT_SVI", "DB_AUDIT_VTI",
        "DB_POLICY_ADMIN", "DB_POLICY_OPER", "DB_POLICY_PUBLIC", "DB_POLICY_SOI", "DB_POLICY_SVI", "DB_POLICY_VTI"
    ]

    public static func contains(_ name: String) -> Bool {
        users.contains(name) || roles.contains(name)
    }
}

public enum DamengPrivilegeCategory: Sendable, Equatable {
    case data
    case structure
    case administration

    private static let dataVerbs: Set<String> = [
        "SELECT", "INSERT", "UPDATE", "DELETE", "EXECUTE", "REFERENCES", "DUMP", "USAGE"
    ]
    private static let structureVerbs: Set<String> = ["CREATE", "ALTER", "DROP", "COMMENT"]
    private static let administeredObjects: Set<String> = [
        "USER", "ROLE", "DATABASE", "TABLESPACE", "PROFILE", "REPLICATE", "LOGIN"
    ]

    // DM also names privileges on the holder's own objects this way: SELECT TABLE, DUMP TABLE, USAGE DOMAIN.
    public static func of(systemPrivilege name: String) -> DamengPrivilegeCategory {
        let normalized = name.uppercased()
        let words = normalized.split(separator: " ").map(String.init)
        guard let verb = words.first, normalized != "CREATE SESSION" else { return .administration }
        if dataVerbs.contains(verb) { return .data }
        if structureVerbs.contains(verb) {
            return administeredObjects.contains(words.last ?? "") ? .administration : .structure
        }
        return .administration
    }

    public static func of(objectPrivilege name: String) -> DamengPrivilegeCategory {
        switch name.uppercased() {
        case "REFERENCES", "ALTER", "INDEX": .structure
        default: .data
        }
    }
}

public enum DamengPrivilegeName {
    private static let allowed = Set("ABCDEFGHIJKLMNOPQRSTUVWXYZ _")

    public static func sanitized(_ raw: String) -> String? {
        let normalized = raw.uppercased()
        guard !normalized.isEmpty, normalized.allSatisfy({ allowed.contains($0) }) else { return nil }
        return normalized
    }
}

public enum DamengPrincipalQueries {
    public static let dbaProbe = DamengPrincipalQuery("SELECT 1 FROM SYS.DBA_USERS WHERE ROWNUM = 1")
    public static let currentUser = DamengPrincipalQuery("SELECT USER")

    // -2201 answers GRANT ... ON SCHEMA, and FLASHBACK, DEBUG and READ do not parse or are invalid on a table.
    public static let tablePrivileges = [
        "SELECT", "INSERT", "UPDATE", "DELETE", "SELECT FOR DUMP", "REFERENCES", "ALTER", "INDEX"
    ]
    public static let columnPrivileges = ["SELECT", "INSERT", "UPDATE", "REFERENCES"]

    // DM has no list of every system privilege; the ones granted to anyone are the ones that can be granted.
    public static func systemPrivilegeCatalog(access: DamengDictionaryAccess) -> DamengPrincipalQuery {
        switch access {
        case .dba:
            DamengPrincipalQuery("SELECT DISTINCT PRIVILEGE FROM SYS.DBA_SYS_PRIVS ORDER BY 1")
        case .session:
            DamengPrincipalQuery("SELECT DISTINCT PRIVILEGE FROM SYS.USER_SYS_PRIVS ORDER BY 1")
        }
    }

    // ALL_USERS has no status, so every account reads as open.
    public static func users(access: DamengDictionaryAccess) -> DamengPrincipalQuery {
        switch access {
        case .dba:
            DamengPrincipalQuery("SELECT USERNAME, ACCOUNT_STATUS FROM SYS.DBA_USERS ORDER BY USERNAME")
        case .session:
            DamengPrincipalQuery("SELECT USERNAME, NULL FROM SYS.ALL_USERS ORDER BY USERNAME")
        }
    }

    public static func roles(access: DamengDictionaryAccess) -> DamengPrincipalQuery {
        switch access {
        case .dba:
            DamengPrincipalQuery("SELECT ROLE FROM SYS.DBA_ROLES ORDER BY ROLE")
        case .session:
            DamengPrincipalQuery("SELECT DISTINCT GRANTED_ROLE FROM SYS.USER_ROLE_PRIVS ORDER BY 1")
        }
    }

    // DBA_ROLE_PRIVS also holds role-to-role grants, such as DBA to VTI.
    public static func roleGrants(access: DamengDictionaryAccess) -> DamengPrincipalQuery {
        switch access {
        case .dba:
            DamengPrincipalQuery("SELECT GRANTEE, GRANTED_ROLE FROM SYS.DBA_ROLE_PRIVS ORDER BY 1, 2")
        case .session:
            DamengPrincipalQuery("SELECT USERNAME, GRANTED_ROLE FROM SYS.USER_ROLE_PRIVS ORDER BY 1, 2")
        }
    }

    // USER_SYS_PRIVS holds the session user's rows and PUBLIC's, under USERNAME.
    public static func systemPrivileges(grantee: String, access: DamengDictionaryAccess) -> DamengPrincipalQuery {
        switch access {
        case .dba:
            DamengPrincipalQuery(
                "SELECT PRIVILEGE, ADMIN_OPTION FROM SYS.DBA_SYS_PRIVS WHERE GRANTEE = ? ORDER BY PRIVILEGE",
                parameters: [grantee]
            )
        case .session:
            DamengPrincipalQuery(
                "SELECT PRIVILEGE, ADMIN_OPTION FROM SYS.USER_SYS_PRIVS WHERE USERNAME = ? ORDER BY PRIVILEGE",
                parameters: [grantee]
            )
        }
    }

    // A column grant is also a row here, one per column, so the rows go uncollapsed to `objectGrants`, which takes the
    // column rows back out. Tables and views only: EXECUTE on a package would show as a table that does not exist.
    public static func objectPrivileges(grantee: String, access: DamengDictionaryAccess) -> DamengPrincipalQuery {
        let (privileges, objects) = access == .dba
            ? ("SYS.DBA_TAB_PRIVS", "SYS.DBA_OBJECTS")
            : ("SYS.ALL_TAB_PRIVS", "SYS.ALL_OBJECTS")
        return DamengPrincipalQuery(
            """
            SELECT p.OWNER, p.TABLE_NAME, p.PRIVILEGE, p.GRANTABLE
            FROM \(privileges) p
            WHERE p.GRANTEE = ?
              AND EXISTS (
                  SELECT 1 FROM \(objects) o
                  WHERE o.OWNER = p.OWNER AND o.OBJECT_NAME = p.TABLE_NAME
                    AND o.OBJECT_TYPE IN ('TABLE', 'VIEW')
              )
            ORDER BY 1, 2, 3
            """,
            parameters: [grantee]
        )
    }

    public static func columnPrivileges(grantee: String, access: DamengDictionaryAccess) -> DamengPrincipalQuery {
        let (view, owner) = access == .dba
            ? ("SYS.DBA_COL_PRIVS", "OWNER")
            : ("SYS.ALL_COL_PRIVS", "TABLE_SCHEMA")
        return DamengPrincipalQuery(
            """
            SELECT \(owner), TABLE_NAME, COLUMN_NAME, PRIVILEGE, GRANTABLE
            FROM \(view)
            WHERE GRANTEE = ?
            ORDER BY 1, 2, 3, 4
            """,
            parameters: [grantee]
        )
    }

    public static func objects(owner: String) -> DamengPrincipalQuery {
        DamengPrincipalQuery(
            """
            SELECT TABLE_NAME FROM SYS.ALL_TABLES WHERE OWNER = ?
            UNION SELECT VIEW_NAME FROM SYS.ALL_VIEWS WHERE OWNER = ?
            ORDER BY 1
            """,
            parameters: [owner, owner]
        )
    }

    public static func columns(owner: String, table: String) -> DamengPrincipalQuery {
        DamengPrincipalQuery(
            "SELECT COLUMN_NAME FROM SYS.ALL_TAB_COLUMNS WHERE OWNER = ? AND TABLE_NAME = ? ORDER BY COLUMN_ID",
            parameters: [owner, table]
        )
    }

    // '!' escapes the pattern: a backslash in a literal means something else when BACKSLASH_ESCAPE is on.
    public static func searchObjects(
        matching text: String,
        limit: Int,
        excludingOwners excluded: [String]
    ) -> DamengPrincipalQuery {
        let ownerFilter = excluded.isEmpty
            ? ""
            : "\n  AND OWNER NOT IN (\(Array(repeating: "?", count: excluded.count).joined(separator: ", ")))"
        return DamengPrincipalQuery(
            """
            SELECT DISTINCT OWNER, OBJECT_NAME FROM SYS.ALL_OBJECTS
            WHERE OBJECT_TYPE IN ('TABLE', 'VIEW')
              AND UPPER(OBJECT_NAME) LIKE ? ESCAPE '!'\(ownerFilter)
            ORDER BY OWNER, OBJECT_NAME
            LIMIT \(max(1, limit))
            """,
            parameters: ["%" + likeEscaped(text.uppercased()) + "%"] + excluded
        )
    }

    // -5504 is "No select privilege on object"; -2106 is a view this build does not have.
    public static func isDictionaryAccessDenied(serverCode: Int32) -> Bool {
        serverCode == -5_504 || serverCode == -2_106
    }

    // MARK: - Rows

    // DM writes LOCKED, EXRIRYED & LOCKED (sic) or EXRIRYED(GRACE) & LOCKED; ALL_USERS has no status and reads as open.
    public static func parseUsers(_ rows: [[String?]]) -> [DamengPrincipalRow] {
        rows.compactMap { row in
            guard let name = cell(row, 0) else { return nil }
            let status = cell(row, 1)?.uppercased() ?? ""
            return DamengPrincipalRow(name: name, isLocked: status.contains("LOCKED"))
        }
    }

    public static func parseNames(_ rows: [[String?]]) -> [String] {
        var seen = Set<String>()
        return rows.compactMap { cell($0, 0) }.filter { seen.insert($0).inserted }
    }

    public static func parseRoleGrants(_ rows: [[String?]]) -> [DamengRoleGrantRow] {
        rows.compactMap { row in
            guard let grantee = cell(row, 0), let role = cell(row, 1) else { return nil }
            return DamengRoleGrantRow(grantee: grantee, role: role)
        }
    }

    public static func parseSystemPrivileges(_ rows: [[String?]]) -> [DamengGrant] {
        merged(rows.compactMap { row in
            guard let privilege = cell(row, 0) else { return nil }
            return DamengGrant(privilege: privilege, securable: .system, isGrantable: isYes(cell(row, 1)))
        })
    }

    // Each DBA_COL_PRIVS row has a twin in DBA_TAB_PRIVS. What is left after taking the twins out are the table grants.
    public static func objectGrants(tableRows: [[String?]], columnRows: [[String?]]) -> [DamengGrant] {
        var twins: [TwinKey: Int] = [:]
        let columnGrants = columnRows.compactMap { row -> DamengGrant? in
            guard let owner = cell(row, 0),
                  let table = cell(row, 1),
                  let column = cell(row, 2),
                  let privilege = cell(row, 3) else { return nil }
            let isGrantable = isYes(cell(row, 4))
            twins[TwinKey(owner: owner, table: table, privilege: privilege, isGrantable: isGrantable), default: 0] += 1
            return DamengGrant(
                privilege: privilege,
                securable: .object(owner: owner, name: table),
                column: column,
                isGrantable: isGrantable
            )
        }
        let tableGrants = tableRows.compactMap { row -> DamengGrant? in
            guard let owner = cell(row, 0),
                  let table = cell(row, 1),
                  let privilege = cell(row, 2) else { return nil }
            let isGrantable = isYes(cell(row, 3))
            let key = TwinKey(owner: owner, table: table, privilege: privilege, isGrantable: isGrantable)
            if let count = twins[key], count > 0 {
                twins[key] = count - 1
                return nil
            }
            return DamengGrant(privilege: privilege, securable: .object(owner: owner, name: table), isGrantable: isGrantable)
        }
        return merged(tableGrants + columnGrants)
    }

    private struct TwinKey: Hashable {
        let owner: String
        let table: String
        let privilege: String
        let isGrantable: Bool
    }

    private struct GrantKey: Hashable {
        let privilege: String
        let securable: DamengSecurable
        let column: String?
    }

    // Two grantors give two rows; the privilege is grantable when either one gave it so.
    private static func merged(_ grants: [DamengGrant]) -> [DamengGrant] {
        var order: [GrantKey] = []
        var grantable: [GrantKey: Bool] = [:]
        for grant in grants {
            let key = GrantKey(privilege: grant.privilege, securable: grant.securable, column: grant.column)
            if let existing = grantable[key] {
                grantable[key] = existing || grant.isGrantable
            } else {
                order.append(key)
                grantable[key] = grant.isGrantable
            }
        }
        return order.map {
            DamengGrant(privilege: $0.privilege, securable: $0.securable, column: $0.column, isGrantable: grantable[$0] ?? false)
        }
    }

    // DBA_ views write YES and NO; ALL_COL_PRIVS writes Y and N.
    private static func isYes(_ value: String?) -> Bool {
        let normalized = value?.trimmingCharacters(in: .whitespaces).uppercased()
        return normalized == "YES" || normalized == "Y"
    }

    private static func cell(_ row: [String?], _ index: Int) -> String? {
        row.indices.contains(index) ? row[index] : nil
    }

    private static func likeEscaped(_ value: String) -> String {
        value
            .replacingOccurrences(of: "!", with: "!!", options: .literal)
            .replacingOccurrences(of: "%", with: "!%", options: .literal)
            .replacingOccurrences(of: "_", with: "!_", options: .literal)
    }
}
