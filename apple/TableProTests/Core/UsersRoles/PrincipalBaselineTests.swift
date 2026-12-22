// A server keeps the NFC and NFD spellings of a name apart, so the check before a save tells them apart too.

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private final class ListedPrincipalDriver: PluginDriverStub, PluginPrincipalManagement, @unchecked Sendable {
    private let principals: [PluginPrincipalInfo]
    private let grants: [PluginGrantInfo]
    private let database: String?

    init(principals: [PluginPrincipalInfo], grants: [PluginGrantInfo] = [], database: String? = nil) {
        self.principals = principals
        self.grants = grants
        self.database = database
    }

    func execute(query: String) async throws -> PluginQueryResult { .empty }
    func fetchPrincipals() async throws -> [PluginPrincipalInfo] { principals }
    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog { PluginPrivilegeCatalog() }
    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] { grants }
    func principalDatabase() async throws -> String? { database }

    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? { nil }
    func generateAlterPrincipalSQL(old: PluginPrincipalDefinition, new: PluginPrincipalDefinition) -> [String]? { nil }
    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? { nil }
    func generateDropPrincipalSQL(principal: PluginPrincipalRef, options: PluginPrincipalDropOptions) -> [String]? { nil }
    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { nil }
    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { nil }
}

struct PrincipalBaselineTests {
    private static let composed = "caf\u{E9}"
    private static let decomposed = "cafe\u{301}"
    private let user = PluginPrincipalRef(name: "U")

    private func table(_ name: String) -> PluginGrantInfo {
        PluginGrantInfo(privilege: "SELECT", scope: .table(database: "app", schema: "public", table: name))
    }

    @Test("The two spellings of a name are two accounts")
    func accountNamesCompareByBytes() async throws {
        let baseline = PrincipalBaseline(principals: [PluginPrincipalInfo(ref: PluginPrincipalRef(name: Self.composed))], grants: [:])
        let driver = ListedPrincipalDriver(principals: [PluginPrincipalInfo(ref: PluginPrincipalRef(name: Self.decomposed))])

        await #expect(throws: PrincipalReviewOutdatedError.self) {
            _ = try await baseline.check(on: driver)
        }
    }

    @Test("The two spellings of a role are two memberships")
    func membershipsCompareByBytes() async throws {
        let baseline = PrincipalBaseline(principals: [PluginPrincipalInfo(ref: user, memberOf: [Self.composed])], grants: [:])
        let driver = ListedPrincipalDriver(principals: [PluginPrincipalInfo(ref: user, memberOf: [Self.decomposed])])

        await #expect(throws: PrincipalReviewOutdatedError.self) {
            _ = try await baseline.check(on: driver)
        }
    }

    @Test("The two spellings of a table are two grants")
    func grantScopesCompareByBytes() async throws {
        let listed = [PluginPrincipalInfo(ref: user)]
        let baseline = PrincipalBaseline(principals: listed, grants: [user: [table(Self.composed)]])
        let driver = ListedPrincipalDriver(principals: listed, grants: [table(Self.decomposed)])

        await #expect(throws: PrincipalReviewOutdatedError.self) {
            _ = try await baseline.check(on: driver)
        }
    }

    @Test("The same bytes pass, attributes and memberships in any order")
    func sameBytesPass() async throws {
        let first = PluginPrincipalAttribute(key: "A", label: "A", isEnabled: true)
        let second = PluginPrincipalAttribute(key: "B", label: "B", isEnabled: false)
        let baseline = PrincipalBaseline(
            principals: [PluginPrincipalInfo(ref: user, attributes: [first, second], memberOf: ["R", Self.composed])],
            grants: [user: [table(Self.composed)]]
        )
        let driver = ListedPrincipalDriver(
            principals: [PluginPrincipalInfo(ref: user, attributes: [second, first], memberOf: [Self.composed, "R"])],
            grants: [table(Self.composed)]
        )

        _ = try await baseline.check(on: driver)
    }

    @Test("A session in another database, or in the other spelling of it, is refused before the list is read")
    func databaseComparesByBytes() async throws {
        let listed = [PluginPrincipalInfo(ref: user)]
        let baseline = PrincipalBaseline(principals: listed, grants: [:], scope: PrincipalListScope(database: Self.composed))

        await #expect(throws: PrincipalDatabaseMovedError.self) {
            _ = try await baseline.check(on: ListedPrincipalDriver(principals: listed, database: Self.decomposed))
        }
        _ = try await baseline.check(on: ListedPrincipalDriver(principals: listed, database: Self.composed))
    }
}
