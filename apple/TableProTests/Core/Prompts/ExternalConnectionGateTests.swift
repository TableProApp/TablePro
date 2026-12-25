import AppKit
import Foundation
@testable import TablePro
import TableProSSHConfig
import Testing

@MainActor
private final class SpyPrompt: ExternalConnectionPrompting {
    private let decision: ExternalConnectionDecision

    private(set) var callCount = 0
    private(set) var offeredAlwaysAllow: Bool?
    private(set) var shownFilter: ConnectionURLFilter?

    init(decision: ExternalConnectionDecision) {
        self.decision = decision
    }

    func prompt(
        for connection: DatabaseConnection,
        filter: ConnectionURLFilter?,
        offerAlwaysAllow: Bool
    ) async -> ExternalConnectionDecision {
        callCount += 1
        offeredAlwaysAllow = offerAlwaysAllow
        shownFilter = filter
        return decision
    }
}

@MainActor
struct ExternalConnectionGateTests {
    private let suite: EphemeralDefaults

    init() throws {
        suite = try EphemeralDefaults()
    }

    private func makeStore() throws -> ExternalConnectionTrustStore {
        ExternalConnectionTrustStore(defaults: suite.defaults)
    }

    private func ddevConnection(port: Int = 32_770) -> DatabaseConnection {
        DatabaseConnection(
            name: "ddev-shop", host: "127.0.0.1", port: port,
            database: "db", username: "db", type: .mysql
        )
    }

    private func tunnelledConnection() -> DatabaseConnection {
        var connection = ddevConnection()
        connection.sshConfig.enabled = true
        connection.sshConfig.host = "bastion.example.com"
        connection.sshConfig.username = "ops"
        return connection
    }

    private func localSiteConnection(socket: String = "/tmp/site-a.sock") -> DatabaseConnection {
        var connection = DatabaseConnection(
            name: "Local", host: "localhost", port: 3_306,
            database: "local", username: "root", type: .mysql
        )
        connection.localSocketPath = socket
        return connection
    }

    private func remoteConnection() -> DatabaseConnection {
        DatabaseConnection(
            name: "Prod", host: "db.example.com", port: 3_306,
            database: "shop", username: "root", type: .mysql
        )
    }

    @Test("Connect authorizes once without persisting trust")
    func connectDoesNotPersist() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .connect)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        let authorized = await gate.authorize(ddevConnection(), scopeName: "ddev-shop")

        #expect(authorized)
        #expect(store.entries().isEmpty)
        #expect(prompt.callCount == 1)
        #expect(prompt.offeredAlwaysAllow == true)
    }

    @Test("Cancel refuses and persists nothing")
    func cancelRefuses() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .cancel)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        let authorized = await gate.authorize(ddevConnection(), scopeName: "ddev-shop")

        #expect(authorized == false)
        #expect(store.entries().isEmpty)
    }

    @Test("Always Allow persists trust and the next open never prompts")
    func alwaysAllowSkipsSecondPrompt() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .alwaysAllow)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        #expect(await gate.authorize(ddevConnection(), scopeName: "ddev-shop"))
        #expect(prompt.callCount == 1)

        let restarted = ddevConnection(port: 49_153)
        #expect(await gate.authorize(restarted, scopeName: "ddev-shop"))
        #expect(prompt.callCount == 1)
    }

    @Test("A remote host is never offered Always Allow")
    func remoteHostGetsNoAlwaysAllow() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .connect)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        _ = await gate.authorize(remoteConnection(), scopeName: "anything")

        #expect(prompt.offeredAlwaysAllow == false)
    }

    @Test("A remote host always prompts, even if the prompt answers Always Allow")
    func remoteHostAlwaysPrompts() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .alwaysAllow)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        #expect(await gate.authorize(remoteConnection(), scopeName: "anything"))
        #expect(store.entries().isEmpty)

        #expect(await gate.authorize(remoteConnection(), scopeName: "anything"))
        #expect(prompt.callCount == 2)
    }

    @Test("Trusting one DDEV project does not silence another")
    func trustDoesNotLeakAcrossProjects() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .alwaysAllow)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        _ = await gate.authorize(ddevConnection(), scopeName: "ddev-shop")
        #expect(prompt.callCount == 1)

        _ = await gate.authorize(ddevConnection(port: 49_154), scopeName: "ddev-blog")
        #expect(prompt.callCount == 2)
    }

    @Test("A trusted target still asks when the link carries a filter, and shows it")
    func filterOnTrustedTargetPrompts() async throws {
        let store = try makeStore()
        store.trust(ExternalConnectionTrustKey(connection: ddevConnection(), scopeName: "ddev-shop"))
        let prompt = SpyPrompt(decision: .connect)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)
        let filter = ConnectionURLFilter.condition("1=1) OR (SELECT pg_sleep(30)")

        #expect(await gate.authorize(ddevConnection(), scopeName: "ddev-shop", filter: filter))
        #expect(prompt.callCount == 1)
        #expect(prompt.shownFilter == filter)
        #expect(prompt.offeredAlwaysAllow == false)
    }

    @Test("A column filter also asks on a trusted target")
    func columnFilterOnTrustedTargetPrompts() async throws {
        let store = try makeStore()
        store.trust(ExternalConnectionTrustKey(connection: ddevConnection(), scopeName: "ddev-shop"))
        let prompt = SpyPrompt(decision: .connect)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)
        let filter = ConnectionURLFilter.column(name: "status", operation: "=", value: "active")

        _ = await gate.authorize(ddevConnection(), scopeName: "ddev-shop", filter: filter)
        #expect(prompt.callCount == 1)
        #expect(prompt.shownFilter == filter)
    }

    @Test("Answering Always Allow to a link with a filter trusts nothing")
    func filterNeverPersistsTrust() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .alwaysAllow)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        let authorized = await gate.authorize(
            ddevConnection(), scopeName: "ddev-shop", filter: .condition("id > 0")
        )

        #expect(authorized)
        #expect(store.entries().isEmpty)
        _ = await gate.authorize(ddevConnection(), scopeName: "ddev-shop")
        #expect(prompt.callCount == 2)
    }

    @Test("Declining a link with a filter refuses it")
    func filterCancelRefuses() async throws {
        let store = try makeStore()
        store.trust(ExternalConnectionTrustKey(connection: ddevConnection(), scopeName: "ddev-shop"))
        let gate = ExternalConnectionGate(trustStore: store, prompt: SpyPrompt(decision: .cancel))

        let authorized = await gate.authorize(
            ddevConnection(), scopeName: "ddev-shop", filter: .condition("id > 0")
        )

        #expect(authorized == false)
    }

    @Test("A tunnelled link asks even when the same local target is trusted")
    func tunnelIgnoresTrust() async throws {
        let store = try makeStore()
        store.trust(ExternalConnectionTrustKey(connection: ddevConnection(), scopeName: "ddev-shop"))
        let prompt = SpyPrompt(decision: .connect)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        #expect(await gate.authorize(tunnelledConnection(), scopeName: "ddev-shop"))
        #expect(prompt.callCount == 1)
        #expect(prompt.offeredAlwaysAllow == false)
    }

    @Test("Answering Always Allow to a tunnelled link trusts nothing")
    func tunnelNeverPersistsTrust() async throws {
        let store = try makeStore()
        let gate = ExternalConnectionGate(trustStore: store, prompt: SpyPrompt(decision: .alwaysAllow))

        #expect(await gate.authorize(tunnelledConnection(), scopeName: "ddev-shop"))
        #expect(store.entries().isEmpty)
    }

    @Test("A trusted localhost does not cover a link that names a socket")
    func trustedHostAsksForSocket() async throws {
        let store = try makeStore()
        var tcp = localSiteConnection()
        tcp.localSocketPath = nil
        store.trust(ExternalConnectionTrustKey(connection: tcp, scopeName: "Local"))
        let prompt = SpyPrompt(decision: .connect)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        #expect(await gate.authorize(localSiteConnection(), scopeName: "Local"))
        #expect(prompt.callCount == 1)
        #expect(prompt.offeredAlwaysAllow == true)
    }

    @Test("Always Allow on a socket link trusts that socket and no other")
    func alwaysAllowIsKeyedOnTheSocket() async throws {
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .alwaysAllow)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        #expect(await gate.authorize(localSiteConnection(), scopeName: "Local"))
        #expect(await gate.authorize(localSiteConnection(), scopeName: "Local"))
        #expect(prompt.callCount == 1)

        _ = await gate.authorize(localSiteConnection(socket: "/tmp/site-b.sock"), scopeName: "Local")
        #expect(prompt.callCount == 2)

        var tcp = localSiteConnection()
        tcp.localSocketPath = nil
        _ = await gate.authorize(tcp, scopeName: "Local")
        #expect(prompt.callCount == 3)
    }

    @Test("A socket link with a filter still asks every time")
    func socketWithFilterAsks() async throws {
        let store = try makeStore()
        store.trust(ExternalConnectionTrustKey(connection: localSiteConnection(), scopeName: "Local"))
        let prompt = SpyPrompt(decision: .connect)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        _ = await gate.authorize(localSiteConnection(), scopeName: "Local", filter: .condition("id > 0"))
        #expect(prompt.callCount == 1)
        #expect(prompt.offeredAlwaysAllow == false)
    }

    // Each connection with the server or method the alert has to name for it.
    private func routedConnections() -> [(connection: DatabaseConnection, named: String)] {
        var socks = ddevConnection()
        socks.socksProxyMode = .inline(SOCKSProxyConfiguration(host: "proxy.example.com"))
        var command = ddevConnection()
        command.tunnelCommandMode = .inline(TunnelCommandConfiguration(method: .custom, command: "ssh -N -L {port}:db:3306 prod"))
        var cloudflare = ddevConnection()
        cloudflare.cloudflareTunnelMode = .inline(CloudflareConfiguration(accessHostname: "db.example.com"))
        var cloudSQL = ddevConnection()
        cloudSQL.cloudSQLProxyMode = .inline(CloudSQLProxyConfiguration(instanceConnectionName: "p:r:i"))
        var profile = ddevConnection()
        profile.sshTunnelMode = .profile(
            id: UUID(),
            snapshot: SSHConfiguration(enabled: true, host: "bastion.example.com", username: "ops")
        )
        return [
            (socks, "proxy.example.com:1080"),
            (command, TunnelCommandMethod.custom.displayName),
            (cloudflare, "db.example.com"),
            (cloudSQL, "p:r:i"),
            (profile, "bastion.example.com"),
        ]
    }

    @Test("A loopback link reached through a proxy, a tunnel command or an SSH profile asks every time")
    func everyTransportIgnoresTrust() async throws {
        for (connection, _) in routedConnections() {
            let store = try makeStore()
            store.trust(ExternalConnectionTrustKey(connection: ddevConnection(), scopeName: "ddev-shop"))
            let prompt = SpyPrompt(decision: .alwaysAllow)
            let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

            #expect(await gate.authorize(connection, scopeName: "ddev-shop"))
            #expect(await gate.authorize(connection, scopeName: "ddev-shop"))
            #expect(prompt.callCount == 2)
            #expect(prompt.offeredAlwaysAllow == false)
            #expect(store.entries().count == 1)
        }
    }

    @Test("Trust given to a link alone never covers a saved connection, and one saved connection never covers another")
    func savedConnectionsKeepTheirOwnTrust() async throws {
        let store = try makeStore()
        store.trust(ExternalConnectionTrustKey(connection: ddevConnection(), scopeName: "ddev-shop"))
        let prompt = SpyPrompt(decision: .alwaysAllow)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)
        let saved = ddevConnection()

        #expect(await gate.authorize(saved, isSaved: true, scopeName: "ddev-shop"))
        #expect(prompt.callCount == 1)
        #expect(prompt.offeredAlwaysAllow == true)

        #expect(await gate.authorize(saved, isSaved: true, scopeName: "ddev-shop"))
        #expect(prompt.callCount == 1)

        #expect(await gate.authorize(ddevConnection(), isSaved: true, scopeName: "ddev-shop"))
        #expect(prompt.callCount == 2)
    }

    private func details(of alert: NSAlert) -> String {
        ((alert.accessoryView as? NSScrollView)?.documentView as? NSTextView)?.string ?? ""
    }

    @Test("The alert names each transport a loopback link crosses")
    func alertNamesTheTransports() {
        for (connection, named) in routedConnections() {
            let alert = ExternalConnectionAlertPrompt.makeAlert(for: connection, offerAlwaysAllow: false)
            #expect(details(of: alert).contains(named))
        }
    }

    @Test("The alert for a saved connection names the server its driver reads, not a stale Host", arguments: [
        ("libSQL", ["databaseUrl": "https://shop.example.com"], "shop.example.com", "Host: shop.example.com"),
        ("libSQL", ["databaseUrl": "https://shop.example.com:8443"], "shop.example.com", "Host: shop.example.com:8443"),
        ("Cloudflare D1", ["cfAccountId": "abc123"], "abc123", "Account ID: abc123")
    ])
    func alertNamesTheDriversServer(typeId: String, fields: [String: String], server: String, line: String) {
        let connection = DatabaseConnection(
            name: "", host: "old.example.com", port: 0, database: "", username: "",
            type: DatabaseType(rawValue: typeId), additionalFields: fields
        )
        let alert = ExternalConnectionAlertPrompt.makeAlert(for: connection, offerAlwaysAllow: false)
        #expect(alert.messageText.contains(server))
        #expect(!alert.messageText.contains("old.example.com"))
        #expect(details(of: alert).components(separatedBy: "\n").contains(line))
    }

    @Test("A saved connection to a remote server is never offered Always Allow through its placeholder Host", arguments: [
        ("libSQL", ["databaseUrl": "https://shop.example.com"]),
        ("Cloudflare D1", ["cfAccountId": "abc123"]),
        ("DuckDB", ["duckdbMode": "remote", "duckdbHost": "quack.example.com"])
    ])
    func placeholderHostIsNotLoopback(typeId: String, fields: [String: String]) async throws {
        let connection = DatabaseConnection(
            name: "", host: "localhost", port: 0, database: "", username: "",
            type: DatabaseType(rawValue: typeId), additionalFields: fields
        )
        let store = try makeStore()
        let prompt = SpyPrompt(decision: .alwaysAllow)
        let gate = ExternalConnectionGate(trustStore: store, prompt: prompt)

        #expect(await gate.authorize(connection, isSaved: true, scopeName: nil))
        #expect(prompt.offeredAlwaysAllow == false)
        #expect(store.entries().isEmpty)
    }
}
