//
//  PrincipalStatementGeneratorTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private final class MockPrincipalDriver: PluginPrincipalManagement, @unchecked Sendable {
    var supportsPrincipalHostScoping = false
    var supportsOwnedObjectReassignment = true
    var supportsRoleMembership = true

    func fetchPrincipals() async throws -> [PluginPrincipalInfo] { [] }
    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog { PluginPrivilegeCatalog() }
    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] { [] }

    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? {
        ["CREATE ROLE \(definition.ref.name)"]
    }

    var makesGrantsWithPrincipal = false
    var createFailure: (any Error)?

    func generateCreatePrincipalSQL(
        definition: PluginPrincipalDefinition,
        grants: [PluginGrantInfo]
    ) throws -> [String]? {
        if let createFailure { throw createFailure }
        guard makesGrantsWithPrincipal else { return nil }
        return ["CREATE KEY \(definition.ref.name) \(grants.map(\.privilege))"]
    }

    var alterResult: [String]? = ["ALTER ROLE alice"]

    func generateAlterPrincipalSQL(
        old: PluginPrincipalDefinition,
        new: PluginPrincipalDefinition
    ) -> [String]? {
        alterResult
    }

    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? {
        ["ALTER ROLE \(principal.name) PASSWORD"]
    }

    func generateDropPrincipalSQL(
        principal: PluginPrincipalRef,
        options: PluginPrincipalDropOptions
    ) -> [String]? {
        options.dropOwned
            ? ["DROP OWNED BY \(principal.name)", "DROP ROLE \(principal.name)"]
            : ["DROP ROLE \(principal.name)"]
    }

    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        ["GRANT TO \(changeSet.principal.name)"]
    }

    var revokeResult: [String]? = ["REVOKE FROM alice"]
    var refusal: String?

    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        revokeResult
    }

    func revokeRefusal(changeSet: PluginPrincipalChangeSet) -> String? {
        refusal
    }
}

struct PrincipalStatementGeneratorTests {
    private let alice = PluginPrincipalRef(name: "alice")

    @Test("Creates run before grants, revokes before grants, drops last")
    func ordersStatements() throws {
        let generator = PrincipalStatementGenerator(driver: MockPrincipalDriver())
        let changes: [PrincipalChange] = [
            .drop(ref: PluginPrincipalRef(name: "bob"), options: PluginPrincipalDropOptions()),
            .modifyGrants(
                PluginPrincipalChangeSet(
                    principal: alice,
                    grantsToAdd: [PluginGrantInfo(privilege: "CONNECT", scope: .database("app"))],
                    grantsToRemove: [PluginGrantInfo(privilege: "CREATE", scope: .database("app"))]
                )
            ),
            .create(PluginPrincipalDefinition(ref: alice))
        ]

        let sql = try generator.generate(changes: changes).map(\.sql)

        #expect(sql == [
            "CREATE ROLE alice",
            "REVOKE FROM alice",
            "GRANT TO alice",
            "DROP ROLE bob"
        ])
    }

    @Test("A server that takes a principal and its grants in one request gets both in it, and each other grant alone")
    func firstGrantsGoWithTheCreate() throws {
        let driver = MockPrincipalDriver()
        driver.makesGrantsWithPrincipal = true
        let grant = { (ref: PluginPrincipalRef) in
            PrincipalChange.modifyGrants(
                PluginPrincipalChangeSet(principal: ref, grantsToAdd: [PluginGrantInfo(privilege: "search", scope: .server)])
            )
        }
        let bob = PluginPrincipalRef(name: "bob")
        let changes: [PrincipalChange] = [grant(alice), grant(bob), .create(PluginPrincipalDefinition(ref: alice))]

        let steps = try PrincipalStatementGenerator(driver: driver).steps(changes: changes)

        #expect(steps.flatMap(\.statements).map(\.sql) == ["CREATE KEY alice [\"search\"]", "GRANT TO bob"])
        #expect(steps.map(\.change.principal) == [alice, bob])
    }

    @Test("Grants that no one request can hold refuse the review with the driver's reason")
    func createRefusalReachesTheReview() {
        let driver = MockPrincipalDriver()
        driver.createFailure = DatabaseError.queryFailed("one set of actions")

        #expect(throws: DatabaseError.self) {
            try PrincipalStatementGenerator(driver: driver).generate(
                changes: [.create(PluginPrincipalDefinition(ref: alice))]
            )
        }
    }

    @Test("Drops and revokes are marked destructive")
    func marksDestructive() throws {
        let generator = PrincipalStatementGenerator(driver: MockPrincipalDriver())
        let statements = try generator.generate(changes: [
            .drop(ref: alice, options: PluginPrincipalDropOptions()),
            .create(PluginPrincipalDefinition(ref: PluginPrincipalRef(name: "carol")))
        ])

        let destructive = statements.filter(\.isDestructive).map(\.sql)
        #expect(destructive == ["DROP ROLE alice"])
    }

    @Test("Drop options reach the driver")
    func passesDropOptions() throws {
        let generator = PrincipalStatementGenerator(driver: MockPrincipalDriver())
        let statements = try generator.generate(changes: [
            .drop(ref: alice, options: PluginPrincipalDropOptions(dropOwned: true))
        ])

        #expect(statements.map(\.sql) == ["DROP OWNED BY alice", "DROP ROLE alice"])
    }

    @Test("A driver returning no statements for an alter is not an error")
    func emptyAlterYieldsNoStatements() throws {
        let driver = MockPrincipalDriver()
        driver.alterResult = []

        let statements = try PrincipalStatementGenerator(driver: driver).generate(changes: [
            .alter(
                old: PluginPrincipalDefinition(ref: alice),
                new: PluginPrincipalDefinition(ref: alice, canLogin: false)
            )
        ])
        #expect(statements.isEmpty)
    }

    @Test("A driver that cannot alter at all still throws")
    func unsupportedAlterThrows() {
        let driver = MockPrincipalDriver()
        driver.alterResult = nil

        #expect(throws: DatabaseError.self) {
            try PrincipalStatementGenerator(driver: driver).generate(changes: [
                .alter(
                    old: PluginPrincipalDefinition(ref: alice),
                    new: PluginPrincipalDefinition(ref: alice, canLogin: false)
                )
            ])
        }
    }

    @Test("An editor script hides nothing when the driver never writes the password")
    func editorScriptHidesNothingTheDriverLeftOut() throws {
        let generator = PrincipalStatementGenerator(driver: MockPrincipalDriver())

        let script = try generator.editorScript(changes: [
            .create(PluginPrincipalDefinition(ref: alice, password: "s3cret")),
            .setPassword(ref: alice, password: "n3w-s3cret")
        ])

        #expect(script.text == "CREATE ROLE alice;\n\nALTER ROLE alice PASSWORD;")
        #expect(!script.hidesPasswords)
    }

    @Test("A revoke the driver refuses fails with the driver's reason")
    func refusedRevokeCarriesTheReason() {
        let driver = MockPrincipalDriver()
        driver.revokeResult = nil
        driver.refusal = "Revoke the column grants first."
        let change = PrincipalChange.modifyGrants(PluginPrincipalChangeSet(
            principal: alice,
            grantsToRemove: [PluginGrantInfo(privilege: "SELECT", scope: .table(database: "app", schema: "s", table: "t"))]
        ))

        #expect {
            _ = try PrincipalStatementGenerator(driver: driver).generate(changes: [change])
        } throws: { error in
            error.localizedDescription.contains("Revoke the column grants first.")
        }
    }
}
