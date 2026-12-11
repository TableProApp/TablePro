import Foundation

// A relation's owner and the privileges held on it, for an engine whose catalog keeps them per relation.
public protocol PluginTableAccess: AnyObject, Sendable {
    // The owner's implicit privileges are listed too, so a relation nobody granted anything on still shows who holds it.
    func fetchTableAccess(table: String, schema: String?) async throws -> PluginTableAccessInfo
    // What gives a copy of the relation the same owner and privileges, as the engine's own dump tool writes it.
    func fetchTableAccessDDL(table: String, schema: String?) async throws -> PluginTableAccessDDL
}

public struct PluginTableAccessInfo: Sendable, Equatable {
    public let owner: String?
    public let privileges: [PluginTablePrivilege]

    public init(owner: String?, privileges: [PluginTablePrivilege]) {
        self.owner = owner
        self.privileges = privileges
    }
}

public struct PluginTablePrivilege: Sendable, Hashable {
    // Nil is every role (PUBLIC).
    public let grantee: String?
    public let grantor: String?
    public let privilege: String
    public let isGrantable: Bool
    // Nil for a privilege on the whole relation.
    public let column: String?
    // The Users & Roles entry that edits this grant; nil when no entry lists the grantee.
    public let principal: PluginPrincipalRef?

    public init(
        grantee: String?,
        grantor: String?,
        privilege: String,
        isGrantable: Bool = false,
        column: String? = nil,
        principal: PluginPrincipalRef? = nil
    ) {
        self.grantee = grantee
        self.grantor = grantor
        self.privilege = privilege
        self.isGrantable = isGrantable
        self.column = column
        self.principal = principal
    }
}

public struct PluginTableAccessDDL: Sendable, Equatable {
    // Run right after the relation's CREATE, before its comments.
    public let ownership: [String]
    // Run last, since a grant can name a column or a partition the script creates.
    public let privileges: [String]

    public init(ownership: [String] = [], privileges: [String] = []) {
        self.ownership = ownership
        self.privileges = privileges
    }

    public var isEmpty: Bool { ownership.isEmpty && privileges.isEmpty }
}
