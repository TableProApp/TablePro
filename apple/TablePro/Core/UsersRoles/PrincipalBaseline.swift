import Foundation
import TableProPluginKit

// The whole list counts, not only the accounts a batch names: roles and role members a statement is written from live
// in other entries. Names, memberships and scopes compare by their bytes, since a server keeps apart spellings String
// equates.
struct PrincipalBaseline: Equatable {
    static let empty = PrincipalBaseline(principals: [], grants: [:])

    let scope: PrincipalListScope
    private let principals: Set<PrincipalEntry>
    private let grants: [PrincipalAccount: GrantsRead]
    // A review's: what the driver's revoke statements for each grantee were generated from, beyond its grants.
    private var revokeBases: [PrincipalAccount: Data?] = [:]

    init(
        principals: [PluginPrincipalInfo],
        grants: [PluginPrincipalRef: [PluginGrantInfo]],
        scope: PrincipalListScope = PrincipalListScope(database: nil)
    ) {
        self.scope = scope
        self.principals = Set(principals.map(PrincipalEntry.init))
        self.grants = Dictionary(
            grants.map { (PrincipalAccount($0.key), GrantsRead(grantee: $0.key, grants: Set($0.value.map(GrantEntry.init)))) },
            uniquingKeysWith: { first, _ in first }
        )
    }

    // What the driver generates a review's revokes from now, for each grantee this baseline reads.
    func keepingRevokeBases(from driver: any PluginPrincipalManagement) -> PrincipalBaseline {
        var kept = self
        kept.revokeBases = Dictionary(uniqueKeysWithValues: grants.map { ($0.key, driver.revokeBasis(for: $0.value.grantee)) })
        return kept
    }

    // The place first, then the list, then each account's grants as they come: a read that fails later cannot hide a
    // change found already. Returns the grants of `unloaded`, which there is nothing yet to compare with.
    func check(
        on driver: any PluginPrincipalManagement,
        readingGrantsOf unloaded: Set<PluginPrincipalRef> = []
    ) async throws -> [PluginPrincipalRef: [PluginGrantInfo]] {
        try await scope.verify(on: driver)
        let listed = try await driver.fetchPrincipals()
        guard Set(listed.map(PrincipalEntry.init)) == principals else { throw PrincipalReviewOutdatedError() }
        for (account, read) in grants {
            let held = Set(try await driver.fetchGrants(for: read.grantee).map(GrantEntry.init))
            guard held == read.grants else { throw PrincipalReviewOutdatedError() }
            // That read refreshed what the driver holds, and equal grants can still go another way with a table revoke.
            if let kept = revokeBases[account], driver.revokeBasis(for: read.grantee) != kept {
                throw PrincipalReviewOutdatedError()
            }
        }
        let live = Set(listed.map { PrincipalAccount($0.ref) })
        var read: [PluginPrincipalRef: [PluginGrantInfo]] = [:]
        // An account gone from the list has no grants to load, and MySQL refuses SHOW GRANTS for it.
        for grantee in unloaded where live.contains(PrincipalAccount(grantee)) {
            read[grantee] = try await driver.fetchGrants(for: grantee)
        }
        return read
    }
}

struct PrincipalAccount: Hashable {
    let name: CatalogName
    let host: CatalogName?

    init(_ ref: PluginPrincipalRef) {
        name = CatalogName(ref.name)
        host = ref.host.map { CatalogName($0) }
    }
}

private struct GrantsRead: Equatable {
    let grantee: PluginPrincipalRef
    let grants: Set<GrantEntry>

    // The grantee's spelling is the key's, so only what was read counts.
    static func == (lhs: GrantsRead, rhs: GrantsRead) -> Bool {
        lhs.grants == rhs.grants
    }
}

private struct PrincipalEntry: Hashable {
    struct Attribute: Hashable {
        let key: String
        let label: String
        let isEnabled: Bool
    }

    let account: PrincipalAccount
    let isRole: Bool
    let canLogin: Bool
    let attributes: [Attribute]
    let memberOf: [CatalogName]
    let connectionLimit: Int?
    let comment: CatalogName?

    init(_ info: PluginPrincipalInfo) {
        account = PrincipalAccount(info.ref)
        isRole = info.isRole
        canLogin = info.canLogin
        attributes = info.attributes
            .map { Attribute(key: $0.key, label: $0.label, isEnabled: $0.isEnabled) }
            .sorted { ($0.key, $0.label) < ($1.key, $1.label) }
        memberOf = info.memberOf.map { CatalogName($0) }.sorted()
        connectionLimit = info.connectionLimit
        comment = info.comment.map { CatalogName($0) }
    }
}

private struct GrantEntry: Hashable {
    let privilege: String
    let level: PluginPrivilegeScope.Level
    // Every name on the way down, so `.table(schema: nil)` stays apart from a schema named "".
    let path: [CatalogName?]
    let isGrantable: Bool

    init(_ grant: PluginGrantInfo) {
        privilege = grant.privilege
        level = grant.scope.level
        isGrantable = grant.isGrantable
        path = switch grant.scope {
        case .server:
            []
        case let .database(name):
            [CatalogName(name)]
        case let .schema(database, schema):
            [CatalogName(database), CatalogName(schema)]
        case let .table(database, schema, table):
            [CatalogName(database), schema.map { CatalogName($0) }, CatalogName(table)]
        case let .column(database, schema, table, column):
            [CatalogName(database), schema.map { CatalogName($0) }, CatalogName(table), CatalogName(column)]
        @unknown default:
            []
        }
    }
}
