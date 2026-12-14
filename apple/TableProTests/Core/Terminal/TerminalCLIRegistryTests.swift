import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

@MainActor
struct TerminalCLIRegistryTests {
    @Test("Each engine with a client lists it, MySQL's mariadb second and MariaDB's first")
    func clientsPerEngine() {
        #expect(TerminalCLIRegistry.entry(for: .postgresql)?.clients.map(\.name) == ["psql"])
        #expect(TerminalCLIRegistry.entry(for: .mysql)?.clients.map(\.name) == ["mysql", "mariadb"])
        #expect(TerminalCLIRegistry.entry(for: .mariadb)?.clients.map(\.name) == ["mariadb", "mysql"])
        #expect(TerminalCLIRegistry.entry(for: .sqlite)?.clients.map(\.name) == ["sqlite3"])
        #expect(TerminalCLIRegistry.entry(for: .redis)?.clients.map(\.name) == ["redis-cli"])
        #expect(TerminalCLIRegistry.entry(for: .mongodb) == nil)
    }

    @Test("A MySQL connection to a server that names itself MariaDB offers MariaDB's client first")
    func mariaDBServerOnTheMySQLDriver() {
        let entry = TerminalCLIRegistry.entry(for: .mysql, serverVersion: "10.11.6-MariaDB")
        #expect(entry?.engine == .mariaDb)
        #expect(entry?.clients.first?.name == "mariadb")
    }

    @Test("Each name is taken for the flavour the core's offer assumes")
    func assumedFlavours() {
        #expect(TerminalCLIRegistry.mysql.flavour == .mySql)
        #expect(TerminalCLIRegistry.mariadb.flavour == .mariaDb)
        #expect(TerminalCLIRegistry.psql.flavour == .unidentified)
    }

    @Test("Menu titles come from a closed set, never interpolated")
    func closedTitles() {
        #expect(TerminalCLIRegistry.openTitle(for: TerminalCLIRegistry.psql) == String(localized: "Open in psql"))
        #expect(TerminalCLIRegistry.openTitle(for: TerminalCLIRegistry.redisCli) == String(localized: "Open in redis-cli"))
        #expect(TerminalCLIRegistry.openTitle(for: nil) == String(localized: "Open in Command-Line Client"))
        #expect(TerminalCLIRegistry.exitedTitle(for: nil) == String(localized: "Shell Exited"))
    }

    @Test("Only a direct route reaches the same server, and each tunnel maps to the core's route")
    func routes() {
        #expect(TerminalCLIRegistry.route(for: []) == .direct)
        #expect(TerminalCLIRegistry.route(for: [.ssh]) == .sshTunnel)
        #expect(TerminalCLIRegistry.route(for: [.socksProxy]) == .socks)
        #expect(TerminalCLIRegistry.route(for: [.cloudSQLProxy]) == .cloudSql)
        #expect(TerminalCLIRegistry.route(for: [.cloudflare]) == .cloudflare)
        #expect(TerminalCLIRegistry.route(for: [.tunnelCommand]) == .tunnelCommand)
        #expect(TerminalCLIRegistry.route(for: [.remoteFile]) == .remoteFile)
    }

    @Test("The target carries the dialed endpoint, the TLS mode and its files")
    func target() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        connection.host = "db.test"
        connection.port = 6432
        connection.username = "tp"
        connection.sslConfig = SSLConfiguration(mode: .verifyIdentity, caCertificatePath: "/tmp/ca.pem")
        let target = TerminalCLIRegistry.target(for: connection, engine: .postgres)

        #expect(target.host == "db.test")
        #expect(target.port == 6432)
        #expect(target.database == "shop")
        #expect(target.user == "tp")
        #expect(target.tls.mode == .verifyFull)
        #expect(target.tls.caFile == "/tmp/ca.pem")
        #expect(target.tls.clientCert == nil)
        #expect(!TerminalCLILauncher.needsSystemRoots(target))
    }

    @Test("A verifying mode with no CA file of its own reads the system's roots")
    func systemRoots() {
        var connection = TestFixtures.makeConnection(type: .redis)
        connection.sslConfig = SSLConfiguration(mode: .verifyCa)
        connection.redisDatabase = 3
        let target = TerminalCLIRegistry.target(for: connection, engine: .redis)

        #expect(TerminalCLILauncher.needsSystemRoots(target))
        #expect(target.redisDatabase == 3)
    }
}
