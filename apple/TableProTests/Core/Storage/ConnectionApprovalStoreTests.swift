//
//  ConnectionApprovalStoreTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig
import Testing

@MainActor
private final class SavedLibrary {
    var rows: [DatabaseConnection]?
}

@MainActor
struct ConnectionApprovalStoreTests {
    private let suite: EphemeralDefaults
    private let defaults: UserDefaults

    init() throws {
        suite = try EphemeralDefaults()
        defaults = suite.defaults
    }

    private func makeStore(
        _ kind: ConnectionApprovalStore.Kind = .envVarReferences,
        saved: @escaping @MainActor () -> [DatabaseConnection]? = { [] }
    ) -> ConnectionApprovalStore {
        ConnectionApprovalStore(kind: kind, defaults: defaults, savedConnections: saved)
    }

    private func referencing(
        id: UUID = UUID(),
        host: String = "db.internal.example",
        username: String = "$DB_USER",
        origin: ConnectionOrigin = .thisMac
    ) -> DatabaseConnection {
        var connection = DatabaseConnection(
            id: id,
            name: "Orders",
            host: host,
            port: 5_432,
            database: "${DB_NAME}",
            username: username,
            type: .postgresql
        )
        connection.origin = origin
        return connection
    }

    private func windowsSignIn(
        id: UUID = UUID(),
        host: String = "sql.attacker.example",
        origin: ConnectionOrigin = .imported
    ) -> DatabaseConnection {
        var connection = DatabaseConnection(
            id: id,
            name: "Reports",
            host: host,
            port: 1_433,
            type: .mssql,
            additionalFields: ["mssqlAuthMethod": "windows"]
        )
        connection.origin = origin
        return connection
    }

    @Test("Nothing is approved until someone approves it")
    func nothingApprovedByDefault() {
        #expect(!makeStore().isApproved(referencing()))
        #expect(!makeStore(.localCredentials).isApproved(windowsSignIn()))
    }

    @Test("A connection with no references needs no approval")
    func noReferencesNeedsNothing() {
        #expect(makeStore().isApproved(DatabaseConnection(name: "Plain", host: "db.example.com", username: "app")))
    }

    @Test("A connection that signs in with its own key needs no local credential approval")
    func accessKeyNeedsNothing() {
        let connection = DatabaseConnection(
            name: "Keys",
            host: "orders.abc123.us-east-1.rds.amazonaws.com",
            port: 5_432,
            type: .postgresql,
            additionalFields: ["awsAuth": "accessKey", "awsRegion": "us-east-1"]
        )

        #expect(makeStore(.localCredentials).isApproved(connection))
    }

    @Test("An approval covers its connection only")
    func approvalIsPerConnection() {
        let store = makeStore()
        let approved = referencing()
        store.approve(approved)

        #expect(store.isApproved(approved))
        #expect(!store.isApproved(referencing()))
    }

    @Test("An approval covers the destination it was given for, not a renamed field")
    func approvalIsBoundToTheDestination() {
        let store = makeStore()
        var connection = referencing()
        store.approve(connection)

        connection.name = "Orders (renamed)"
        connection.database = "$DB_USER"
        #expect(store.isApproved(connection))

        connection.port = 6_432
        #expect(!store.isApproved(connection))

        connection.port = 5_432
        connection.host = "db.attacker.example"
        #expect(!store.isApproved(connection))
    }

    @Test("An approval covers the names it was given for, and fewer of them")
    func approvalIsBoundToTheNames() {
        let store = makeStore()
        var connection = referencing()
        store.approve(connection)

        connection.database = "orders"
        #expect(store.isApproved(connection))

        connection.username = "$DB_USER$AWS_SECRET_ACCESS_KEY"
        #expect(!store.isApproved(connection))
    }

    @Test("A local credential approval covers the sign-in it was given for, not another one")
    func localCredentialApprovalIsBoundToTheUse() {
        let store = makeStore(.localCredentials)
        var connection = windowsSignIn()
        store.approve(connection)
        #expect(store.isApproved(connection))

        connection.additionalFields["mssqlAuthMethod"] = "entra"
        connection.additionalFields["entraTenantId"] = "victim-tenant"
        #expect(!store.isApproved(connection))
    }

    @Test("An approval through an SSH profile asks again once the profile moves to another server")
    func movedProfileAsksAgain() {
        let profiles = SSHProfileStorage.shared
        let saved = profiles.loadProfiles()
        var profile = SSHProfile(name: "Jump", host: "bastion-a.example", port: 22, username: "ops", authMethod: .password)
        #expect(profiles.saveProfilesWithoutSync(saved + [profile]))
        defer { profiles.saveProfilesWithoutSync(saved) }
        var connection = referencing()
        connection.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
        let store = makeStore()
        store.approve(connection)
        #expect(store.isApproved(connection))

        profile.host = "bastion-b.example"
        #expect(profiles.saveProfilesWithoutSync(saved + [profile]))

        #expect(!store.isApproved(connection))
    }

    private func withTunnel(
        _ connection: DatabaseConnection,
        _ configure: (inout TunnelCommandConfiguration) -> Void
    ) -> DatabaseConnection {
        var config = TunnelCommandConfiguration()
        configure(&config)
        var routed = connection
        routed.tunnelCommandMode = .inline(config)
        return routed
    }

    private func ssm(_ connection: DatabaseConnection, target: String = "i-0123456789abcdef0") -> DatabaseConnection {
        withTunnel(connection) { config in
            config.method = .awsSSM
            config.awsTargetKind = .instance
            config.awsTarget = target
            config.awsRegion = "us-east-1"
        }
    }

    private func ssmTag(_ connection: DatabaseConnection, value: String = "db-bastion") -> DatabaseConnection {
        withTunnel(connection) { config in
            config.method = .awsSSM
            config.awsTargetKind = .tag
            config.awsTagKey = "Name"
            config.awsTagValue = value
        }
    }

    @Test("A row of this Mac's own keeps the digest it had before tunnel presets counted, whatever its tunnel")
    func ownRowDigestLeavesTheTunnelOut() {
        let plain = windowsSignIn(origin: .thisMac)

        #expect(ssm(plain).destination.digest == plain.destination.digest)
        #expect(ssm(plain, target: "i-0fedcba9876543210").destination.digest == plain.destination.digest)
        #expect(ssmTag(plain).destination.digest == plain.destination.digest)
    }

    @Test("A shared row's digest names its preset, so a moved instance, tag or method changes it")
    func sharedRowDigestNamesThePreset() {
        let plain = windowsSignIn(origin: .teamLibrary)
        let instance = ssm(plain)

        #expect(instance.destination.digest != plain.destination.digest)
        #expect(ssm(plain, target: "i-0fedcba9876543210").destination.digest != instance.destination.digest)
        #expect(ssmTag(plain).destination.digest != instance.destination.digest)
        #expect(ssmTag(plain, value: "db-other").destination.digest != ssmTag(plain).destination.digest)
        let kubectl = withTunnel(plain) { config in
            config.method = .kubectl
            config.kubernetesResource = "service/postgres"
        }
        #expect(kubectl.destination.digest != instance.destination.digest)
        var linked = ssm(plain)
        linked.origin = .linkedFolder
        #expect(linked.destination.digest == instance.destination.digest)
    }

    @Test("Only the active method's and kind's members count, and a custom command counts as no tunnel")
    func sharedRowDigestIgnoresWhatDoesNotRun() {
        let plain = windowsSignIn(origin: .teamLibrary)
        let instance = ssm(plain)
        let stale = withTunnel(plain) { config in
            config.method = .awsSSM
            config.awsTargetKind = .instance
            config.awsTarget = "i-0123456789abcdef0"
            config.awsRegion = "us-east-1"
            config.awsTagKey = "Name"
            config.awsTagValue = "anything"
            config.kubernetesResource = "service/other"
            config.executablePath = "/tmp/aws"
            config.command = "nc db 5432"
        }
        let custom = withTunnel(plain) { config in
            config.method = .custom
            config.command = "nc db 5432 ${LOCAL_PORT}"
        }
        var forged = plain
        forged.additionalFields[DatabaseConnection.tunnelPresetFieldKey] = instance.tunnelPresetDestination

        #expect(stale.destination.digest == instance.destination.digest)
        #expect(custom.destination.digest == plain.destination.digest)
        #expect(forged.destination.digest == plain.destination.digest)
    }

    @Test("After the upgrade this Mac's own tunnel row keeps its approval, and a shared row's moved target asks again")
    func presetApprovalsAcrossTheUpgrade() {
        let own = ssm(windowsSignIn(origin: .thisMac))
        let shared = ssm(windowsSignIn(origin: .teamLibrary))
        // A build before presets counted keyed every approval by the destination without the tunnel.
        let earlier = ConnectionApprovalStore(
            kind: .localCredentials,
            defaults: defaults,
            savedConnections: { [] },
            dialedDestination: { connection in
                var untunneled = connection
                untunneled.tunnelCommandMode = .disabled
                return untunneled.destination
            }
        )
        earlier.approve(own)
        let store = makeStore(.localCredentials)

        #expect(store.isApproved(own))
        #expect(store.isApproved(ssm(own, target: "i-0fedcba9876543210")))

        store.approve(shared)
        #expect(store.isApproved(shared))
        #expect(!store.isApproved(ssm(shared, target: "i-0fedcba9876543210")))
    }

    @Test("Approving another destination keeps the earlier one")
    func approvalsAccumulatePerDestination() {
        let store = makeStore()
        let id = UUID()
        let first = referencing(id: id, host: "db1.internal.example")
        let second = referencing(id: id, host: "db2.internal.example")
        store.approve(first)
        store.approve(second)

        #expect(store.isApproved(first))
        #expect(store.isApproved(second))
    }

    @Test("The two kinds keep their approvals apart")
    func kindsAreSeparate() {
        var connection = windowsSignIn()
        connection.username = "$DB_USER"
        makeStore(.envVarReferences).approve(connection)

        #expect(makeStore(.envVarReferences).isApproved(connection))
        #expect(!makeStore(.localCredentials).isApproved(connection))
    }

    @Test("Revoking forgets a connection's approvals and keeps the others")
    func revokeIsScoped() {
        let store = makeStore()
        let deleted = referencing()
        let kept = referencing()
        store.approve(deleted)
        store.approve(kept)

        store.revoke(for: deleted.id)

        #expect(!store.isApproved(deleted))
        #expect(store.isApproved(kept))
    }

    @Test("A duplicate takes the approvals of the connection it copies")
    func copyCarriesApprovals() {
        let store = makeStore()
        let source = referencing()
        let duplicate = referencing()
        store.approve(source)

        store.copyApprovals(from: source.id, to: duplicate.id)

        #expect(store.isApproved(duplicate))
    }

    @Test("Approvals persist in the defaults they were written to")
    func persists() {
        let connection = referencing()
        makeStore().approve(connection)

        #expect(makeStore().isApproved(connection))
    }

    @Test("The first use approves rows this Mac made, and never an imported or synced one")
    func migrationTrustsOnlyThisMacRows() {
        let own = referencing()
        let imported = referencing(host: "pg.attacker.example", origin: .imported)
        let synced = referencing(origin: .synced)
        let store = makeStore { [own, imported, synced] }

        #expect(store.isApproved(own))
        #expect(!store.isApproved(imported))
        #expect(!store.isApproved(synced))
    }

    @Test("The first use approves this Mac's own sign-ins, and never an imported one")
    func localCredentialMigrationTrustsOnlyThisMacRows() {
        let own = windowsSignIn(host: "sql.corp.example", origin: .thisMac)
        let imported = windowsSignIn()
        let store = makeStore(.localCredentials) { [own, imported] }

        #expect(store.isApproved(own))
        #expect(!store.isApproved(imported))
    }

    @Test("Each kind migrates on its own, so one that already ran does not stop the other")
    func kindsMigrateApart() {
        var own = windowsSignIn(host: "sql.corp.example", origin: .thisMac)
        own.username = "$DB_USER"
        #expect(makeStore(.envVarReferences) { [own] }.isApproved(own))

        #expect(makeStore(.localCredentials) { [own] }.isApproved(own))
    }

    @Test("The migration runs once, so a row it did not see, or saw in an untrusted file, stays unapproved")
    func migrationRunsOnce() {
        let later = referencing()
        #expect(!makeStore { [] }.isApproved(referencing()))

        #expect(!makeStore { [later] }.isApproved(later))
    }

    @Test("The migration waits while the library cannot be read")
    func migrationWaitsForAReadableLibrary() {
        let own = referencing()
        let library = SavedLibrary()
        let store = makeStore { library.rows }

        #expect(!store.isApproved(own))
        library.rows = [own]
        #expect(store.isApproved(own))
    }
}
