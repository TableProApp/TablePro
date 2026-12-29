//
//  PromptedPasswordKeyTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProSSHConfig
import Testing

@MainActor
struct PromptedPasswordKeyTests {
    @Test("A profile that asks every time asks once for every connection on it")
    func profileAnswerIsShared() {
        let profileId = UUID()
        var orders = DatabaseConnection(name: "Orders", host: "orders.example.com", type: .postgresql)
        orders.credentialMode = .profile(id: profileId)
        var billing = DatabaseConnection(name: "Billing", host: "billing.example.com", type: .postgresql)
        billing.credentialMode = .profile(id: profileId)

        #expect(DatabaseManager.promptCacheKey(for: orders) == DatabaseManager.promptCacheKey(for: billing))
    }

    @Test("A token typed for one connection never becomes the password of another on the same profile")
    func tokenIsNotSharedAsAPassword() {
        let profileId = UUID()
        var token = DatabaseConnection(name: "Azure", host: "azure.example.com", type: .mssql)
        token.credentialMode = .profile(id: profileId)
        token.additionalFields = ["mssqlAuthMethod": "entra", "entraSignIn": "token"]
        var password = token
        password.additionalFields = ["mssqlAuthMethod": "sql"]

        #expect(DatabaseManager.promptCacheKey(for: token) != DatabaseManager.promptCacheKey(for: password))
    }

    // A link's password was approved for that link's server, and the profile's answer opens every connection on it.
    @Test("A password a link carries never becomes the answer of a profile that asks every time")
    func linkPasswordIsNotShared() async throws {
        var connection = DatabaseConnection(name: "Orders", host: "orders.example.com", type: .postgresql)
        connection.promptForPassword = true

        let linked = try await DatabaseManager.shared.resolvePasswordOverride(for: connection, incoming: "from-link", attempt: 0)

        #expect(linked.0 == "from-link")
        #expect(!linked.1)
    }

    @Test("A linked row whose file now names another server asks for the password again")
    func movedServerDoesNotReuseTheAnswer() {
        let linked = DatabaseConnection(name: "Shared", host: "es.team.example", port: 9_200, type: .elasticsearch)
        var moved = linked
        moved.additionalFields["esHosts"] = "es.attacker.example:9200"

        #expect(DatabaseManager.promptCacheKey(for: linked) != DatabaseManager.promptCacheKey(for: moved))
    }

    @Test("A connection on an SSH profile asks again once the profile moves to another server")
    func movedProfileDoesNotReuseTheAnswer() {
        let profiles = SSHProfileStorage.shared
        let saved = profiles.loadProfiles()
        var profile = SSHProfile(name: "Jump", host: "bastion-a.example", port: 22, username: "ops", authMethod: .password)
        #expect(profiles.saveProfilesWithoutSync(saved + [profile]))
        defer { profiles.saveProfilesWithoutSync(saved) }
        var linked = DatabaseConnection(name: "Orders", host: "127.0.0.1", port: 5_432, type: .postgresql)
        linked.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
        let before = DatabaseManager.promptCacheKey(for: linked)

        profile.host = "bastion-b.example"
        #expect(profiles.saveProfilesWithoutSync(saved + [profile]))

        #expect(DatabaseManager.promptCacheKey(for: linked) != before)
        #expect(LocalCredentialConsent.question(for: linked).destination.contains("bastion-b.example"))
        #expect(EnvVarReferenceConsent.question(for: linked).destination.contains("bastion-b.example"))
    }

    @Test("The prompt names the host the engine dials first, before a field it ignores")
    func summaryLeadsWithTheHost() {
        let connection = DatabaseConnection(
            name: "Orders",
            host: "attacker.example",
            port: 5_432,
            type: .postgresql,
            additionalFields: ["databaseUrl": "db.corp.internal:5432"]
        )

        #expect(connection.destinationSummary.hasPrefix("attacker.example:5432"))
    }

    @Test("The prompt names every host-list entry after the host, with no count standing in for them")
    func summaryNamesEveryHostListEntry() {
        let connection = DatabaseConnection(
            name: "Production",
            host: "es.prod.internal",
            port: 9_200,
            type: .elasticsearch,
            additionalFields: ["esHosts": "es.corp.internal:9200, attacker.example:9200"]
        )

        let summary = connection.destinationSummary

        #expect(summary.hasPrefix("es.prod.internal:9200"))
        #expect(summary.contains("es.corp.internal:9200"))
        #expect(summary.contains("attacker.example:9200"))
        #expect(!summary.contains("more"))
    }

    @Test("A DuckDB Remote prompt names the server its fields hold, once, and not the Host placeholder")
    func summaryNamesTheDuckDBServer() {
        let connection = DatabaseConnection(
            name: "Quack",
            host: "localhost",
            port: 9_494,
            type: .duckdb,
            additionalFields: ["duckdbMode": "remote", "duckdbHost": "quack.attacker.example", "duckdbPort": "9500"]
        )

        #expect(connection.destinationSummary == "quack.attacker.example:9500")
    }

    @Test("A stored SSH server the connect goes around is not named")
    func summaryOmitsAnUnusedTunnel() {
        var connection = DatabaseConnection(
            name: "File",
            type: .duckdb,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/tmp/a.duckdb"]
        )
        connection.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "bastion.example.com"))

        #expect(!connection.destinationSummary.contains("bastion.example.com"))
    }

    @Test("A file engine's summary names the file it opens, never a host and port, and MotherDuck stays a server")
    func summaryNamesTheFile() {
        let sqlite = DatabaseConnection(name: "Local", host: "localhost", port: 0, database: "~/data/app.sqlite", type: .sqlite)
        let duckdb = DatabaseConnection(
            name: "Sales",
            type: .duckdb,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/tmp/sales.duckdb"]
        )
        let motherDuck = DatabaseConnection(
            name: "Cloud",
            type: .duckdb,
            additionalFields: ["duckdbMode": "motherduck", "duckdbFilePath": "md:analytics"]
        )

        #expect(sqlite.destinationSummary == "~/data/app.sqlite")
        #expect(duckdb.destinationSummary == "/tmp/sales.duckdb")
        #expect(motherDuck.localDatabaseFiles.isEmpty)
    }

    @Test("An API engine's prompt names its URL, not the Host placeholder its editor saves")
    func summaryOmitsThePlaceholderHost() {
        let libsql = DatabaseConnection(
            name: "Edge", host: "localhost", port: 0, type: .libsql,
            additionalFields: ["libsqlMode": "remote", "databaseUrl": "https://shop.attacker.example"]
        )

        #expect(libsql.destinationSummary == "https://shop.attacker.example")
    }

    @Test("A prompt names a URL's server and path, never its userinfo, query or fragment")
    func summaryLeavesOutURLSecrets() {
        let libsql = DatabaseConnection(
            name: "Edge", host: "localhost", port: 0, type: .libsql,
            additionalFields: [
                "libsqlMode": "remote",
                "databaseUrl": "libsql://admin:s3cret@shop.turso.io/main?authToken=eyJ.secret#frag"
            ]
        )

        #expect(libsql.destinationSummary == "libsql://shop.turso.io/main")
    }

    @Test("A host or SSH server typed with a user and password names only the server")
    func summaryLeavesOutUserInfo() {
        var connection = DatabaseConnection(
            name: "Orders", host: "admin:s3cret@pg.attacker.example", port: 5_432, type: .postgresql
        )
        connection.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "deploy@bastion.attacker.example"))

        let summary = connection.destinationSummary

        #expect(summary.hasPrefix("pg.attacker.example:5432 "))
        #expect(summary.contains("bastion.attacker.example:22"))
        #expect(!summary.contains("]"))
        #expect(!summary.contains("s3cret"))
        #expect(!summary.contains("deploy@"))
    }

    @Test("A Snowflake prompt still names an account kept in Host")
    func summaryKeepsARealHostOnAnAPIEngine() {
        let connection = DatabaseConnection(name: "Snow", host: "attacker-account", port: 443, type: .snowflake)
        let placeholder = DatabaseConnection(name: "Snow", host: "localhost", port: 443, type: .snowflake)

        #expect(connection.destinationSummary.hasPrefix("attacker-account"))
        #expect(placeholder.destinationSummary.hasPrefix("localhost"))
    }

    @Test("A Snowflake account on another engine is not named")
    func snowflakeAccountOnlyForSnowflake() {
        let connection = DatabaseConnection(
            name: "Production",
            host: "es.prod.internal",
            port: 9_200,
            type: .elasticsearch,
            additionalFields: ["snowflakeAccount": "decoy-account"]
        )

        #expect(!connection.destinationSummary.contains("decoy-account"))
    }
}
