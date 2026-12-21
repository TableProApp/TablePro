import Foundation
import TableProPluginKit

// The whole list counts, not only the accounts a batch names: roles and role members a statement is written from live
// in other entries.
struct PrincipalBaseline: Equatable {
    static let empty = PrincipalBaseline(principals: [], grants: [:])

    let principals: Set<PluginPrincipalInfo>
    let grants: [PluginPrincipalRef: Set<PluginGrantInfo>]

    init(principals: [PluginPrincipalInfo], grants: [PluginPrincipalRef: [PluginGrantInfo]]) {
        self.principals = Set(principals.map(Self.normalized))
        self.grants = grants.mapValues { Set($0) }
    }

    // The list first, then each account's grants as they come: a read that fails later cannot hide a change found
    // already. Returns the grants of `unloaded`, which there is nothing yet to compare with.
    func check(
        on driver: any PluginPrincipalManagement,
        readingGrantsOf unloaded: Set<PluginPrincipalRef> = []
    ) async throws -> [PluginPrincipalRef: [PluginGrantInfo]] {
        let listed = try await driver.fetchPrincipals()
        guard Set(listed.map(Self.normalized)) == principals else { throw PrincipalReviewOutdatedError() }
        for (grantee, held) in grants {
            guard Set(try await driver.fetchGrants(for: grantee)) == held else { throw PrincipalReviewOutdatedError() }
        }
        let live = Set(listed.map(\.ref))
        var read: [PluginPrincipalRef: [PluginGrantInfo]] = [:]
        // An account gone from the list has no grants to load, and MySQL refuses SHOW GRANTS for it.
        for grantee in unloaded where live.contains(grantee) {
            read[grantee] = try await driver.fetchGrants(for: grantee)
        }
        return read
    }

    private static func normalized(_ info: PluginPrincipalInfo) -> PluginPrincipalInfo {
        PluginPrincipalInfo(
            ref: info.ref,
            isRole: info.isRole,
            canLogin: info.canLogin,
            attributes: info.attributes.sorted { ($0.key, $0.label) < ($1.key, $1.label) },
            memberOf: info.memberOf.sorted(),
            connectionLimit: info.connectionLimit,
            comment: info.comment
        )
    }
}
