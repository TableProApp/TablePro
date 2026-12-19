import Foundation

public enum DamengSecurable: Hashable, Sendable {
    case system
    case object(owner: String, name: String)
}

public struct DamengGrant: Hashable, Sendable {
    public let privilege: String
    public let securable: DamengSecurable
    public let column: String?
    // WITH ADMIN OPTION on a system privilege, WITH GRANT OPTION on an object privilege.
    public let isGrantable: Bool

    public init(privilege: String, securable: DamengSecurable, column: String? = nil, isGrantable: Bool = false) {
        self.privilege = privilege
        self.securable = securable
        self.column = column
        self.isGrantable = isGrantable
    }
}

// nil means DM cannot express the change, or it would touch a built-in principal. A name outside `roles` is a user or
// a staged create. Statements measured on DM 8.1.3.
public struct DamengPrincipalStatements: Sendable {
    public let roles: Set<String>

    public init(roles: Set<String>) {
        self.roles = roles
    }

    // MARK: - Principals

    public func create(name: String, password: String?, canLogin: Bool, memberOf: [String]) -> [String]? {
        guard !name.isEmpty, !name.unicodeScalars.contains("\0") else { return nil }
        var statements: [String]
        if canLogin {
            guard let identified = Self.identifiedBy(password) else { return nil }
            statements = ["CREATE USER \(Self.quoted(name)) \(identified)"]
        } else {
            statements = ["CREATE ROLE \(Self.quoted(name))"]
        }
        statements += memberOf.sorted().map { "GRANT \(Self.quoted($0)) TO \(Self.quoted(name))" }
        return statements
    }

    // A built-in account or role keeps the login and membership DM gave it: locking SYSDBA or taking DBA from it
    // leaves no administrator.
    public func alter(
        name: String,
        oldCanLogin: Bool,
        newCanLogin: Bool,
        oldMemberOf: [String],
        newMemberOf: [String]
    ) -> [String]? {
        guard !DamengBuiltInPrincipals.contains(name) else { return nil }
        var statements: [String] = []
        if oldCanLogin != newCanLogin {
            guard !roles.contains(name) else { return nil }
            statements.append("ALTER USER \(Self.quoted(name)) ACCOUNT \(newCanLogin ? "UNLOCK" : "LOCK")")
        }
        let old = Set(oldMemberOf)
        let new = Set(newMemberOf)
        statements += old.subtracting(new).sorted().map { "REVOKE \(Self.quoted($0)) FROM \(Self.quoted(name))" }
        statements += new.subtracting(old).sorted().map { "GRANT \(Self.quoted($0)) TO \(Self.quoted(name))" }
        return statements
    }

    // The preset administrators rotate their passwords this way; SYS never logs in.
    public func setPassword(name: String, password: String) -> [String]? {
        guard !roles.contains(name),
              !DamengBuiltInPrincipals.roles.contains(name),
              name != "SYS",
              let identified = Self.identifiedBy(password) else { return nil }
        return ["ALTER USER \(Self.quoted(name)) \(identified)"]
    }

    // No CASCADE: a user who owns objects fails with -2639 instead of losing them.
    public func drop(name: String) -> [String]? {
        guard !DamengBuiltInPrincipals.contains(name) else { return nil }
        return [roles.contains(name) ? "DROP ROLE \(Self.quoted(name))" : "DROP USER \(Self.quoted(name))"]
    }

    // MARK: - Privileges

    public func grantStatements(_ grants: [DamengGrant], to grantee: String) -> [String]? {
        groups(grants).compactMap { group in
            guard let clause = Self.clause(group) else { return nil }
            let target = Self.target(group.key.securable).map { " ON \($0)" } ?? ""
            let option: String
            if group.key.isGrantable {
                option = group.key.securable == .system ? " WITH ADMIN OPTION" : " WITH GRANT OPTION"
            } else {
                option = ""
            }
            return "GRANT \(clause)\(target) TO \(Self.quoted(grantee))\(option)"
        }
    }

    // DM revokes an object privilege only from the whole table (-5658), and that also takes the privilege off every
    // column, so a column revoke is refused and a column grant of a revoked table privilege is granted back. `held` is
    // what the grantee holds; without it a table revoke is refused, since what it takes along is unknown. An object
    // revoke needs CASCADE once the privilege was grantable (-5582); a system or role revoke does not parse with it.
    public func revokeStatements(_ grants: [DamengGrant], from grantee: String, held: [DamengGrant]?) -> [String]? {
        guard !grants.contains(where: { $0.column != nil }) else { return nil }
        let revokedObjects = Set(grants.compactMap { grant -> RevokedObject? in
            guard case .object = grant.securable else { return nil }
            return RevokedObject(privilege: grant.privilege.uppercased(), securable: grant.securable)
        })
        guard revokedObjects.isEmpty || held != nil else { return nil }
        let revokes = groups(grants.map {
            DamengGrant(privilege: $0.privilege, securable: $0.securable)
        }).compactMap { group -> String? in
            guard let clause = Self.clause(group) else { return nil }
            guard let target = Self.target(group.key.securable) else {
                return "REVOKE \(clause) FROM \(Self.quoted(grantee))"
            }
            return "REVOKE \(clause) ON \(target) FROM \(Self.quoted(grantee)) CASCADE"
        }
        let regranted = (held ?? []).filter { grant in
            grant.column != nil
                && revokedObjects.contains(RevokedObject(privilege: grant.privilege.uppercased(), securable: grant.securable))
        }
        return revokes + (grantStatements(regranted, to: grantee) ?? [])
    }

    private struct RevokedObject: Hashable {
        let privilege: String
        let securable: DamengSecurable
    }

    private struct GroupKey: Hashable {
        let securable: DamengSecurable
        let isGrantable: Bool
    }

    private struct Group {
        let key: GroupKey
        var privileges: [String] = []
        var columns: [String: [String]] = [:]
    }

    private func groups(_ grants: [DamengGrant]) -> [Group] {
        var order: [GroupKey] = []
        var byKey: [GroupKey: Group] = [:]
        for grant in grants {
            guard let privilege = DamengPrivilegeName.sanitized(grant.privilege) else { continue }
            if grant.column != nil, grant.securable == .system { continue }
            let key = GroupKey(securable: grant.securable, isGrantable: grant.isGrantable)
            if byKey[key] == nil {
                order.append(key)
                byKey[key] = Group(key: key)
            }
            if let column = grant.column {
                var columns = byKey[key]?.columns[privilege] ?? []
                if !columns.contains(column) { columns.append(column) }
                byKey[key]?.columns[privilege] = columns
            } else if byKey[key]?.privileges.contains(privilege) == false {
                byKey[key]?.privileges.append(privilege)
            }
        }
        return order.compactMap { byKey[$0] }
    }

    private static func clause(_ group: Group) -> String? {
        let parts = group.privileges + group.columns.sorted { $0.key < $1.key }.map { privilege, columns in
            "\(privilege) (\(columns.map(quoted).joined(separator: ", ")))"
        }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }

    private static func target(_ securable: DamengSecurable) -> String? {
        switch securable {
        case .system:
            nil
        case let .object(owner, name):
            "\(quoted(owner)).\(quoted(name))"
        }
    }

    // The password goes in double quotes, where a doubled quote is one quote and a quote, backslash, semicolon or
    // space is itself. A single-quoted password is a syntax error (-2007).
    private static func identifiedBy(_ password: String?) -> String? {
        guard let password, !password.isEmpty, !password.unicodeScalars.contains("\0") else { return nil }
        return "IDENTIFIED BY \(quoted(password))"
    }

    // Scalar by scalar, so a quote followed by a combining mark is still doubled.
    public static func quoted(_ name: String) -> String {
        var scalars = String.UnicodeScalarView()
        scalars.append("\"")
        for scalar in name.unicodeScalars {
            scalars.append(scalar)
            if scalar == "\"" { scalars.append(scalar) }
        }
        scalars.append("\"")
        return String(scalars)
    }
}
