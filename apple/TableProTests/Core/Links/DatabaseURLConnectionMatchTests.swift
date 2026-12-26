//
//  DatabaseURLConnectionMatchTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import TableProRedisCore
import Testing

@testable import TablePro
@testable import TableProSSHConfig

@MainActor
struct DatabaseURLConnectionMatchTests {
    private let siteA = "/Users/me/Library/Application Support/Local/run/aaa/mysql/mysqld.sock"
    private let siteB = "/Users/me/Library/Application Support/Local/run/bbb/mysql/mysqld.sock"

    private func saved(socket: String? = nil, host: String = "localhost", port: Int = 3_306) -> DatabaseConnection {
        var connection = DatabaseConnection(
            name: "Site", host: host, port: port, database: "local", username: "root", type: .mysql
        )
        connection.localSocketPath = socket
        return connection
    }

    private func parsed(_ url: String) throws -> ParsedConnectionURL {
        try ConnectionURLParser.parse(url).get()
    }

    private func socketURL(_ path: String, scheme: String = "mysql", user: String = "root", database: String = "local") -> String {
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? path
        return "\(scheme)://\(user)@localhost/\(database)?socket=\(encoded)"
    }

    @Test("A SQL Server instance opens from the URL copied from it", arguments: [1_433, 51_433])
    func instanceMatchesItsOwnURL(port: Int) throws {
        let connection = DatabaseConnection(
            name: "Sales", host: "sql01\\SALES", port: port, database: "app", username: "sa", type: .mssql
        )
        let link = try parsed(ConnectionURLFormatter.format(connection, password: "pw", sshPassword: nil))
        #expect(DatabaseURLConnectionMatch.matches(saved: connection, parsed: link))
        for other in ["sqlserver://sa:pw@sql01\\SALES:1433/app", "sqlserver://sa@sql01\\SALES:1433/app", "sqlserver://sa@sql01/app"] {
            #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed(other)), "\(other)")
        }
    }

    @Test("Two saved sites that differ only by socket each open from their own link")
    func socketPicksTheSite() throws {
        let connections = [saved(socket: siteA), saved(socket: siteB)]

        let forB = try parsed(socketURL(siteB))
        let matched = connections.filter { DatabaseURLConnectionMatch.matches(saved: $0, parsed: forB) }

        #expect(matched.count == 1)
        #expect(matched.first?.localSocketPath == siteB)
    }

    @Test("A socket link never opens a saved TCP connection to the same database")
    func socketLinkSkipsTCP() throws {
        #expect(!DatabaseURLConnectionMatch.matches(saved: saved(), parsed: try parsed(socketURL(siteA))))
    }

    @Test("A TCP link never opens a saved socket connection")
    func tcpLinkSkipsSocket() throws {
        let link = try parsed("mysql://root@localhost/local")
        #expect(!DatabaseURLConnectionMatch.matches(saved: saved(socket: siteA), parsed: link))
        #expect(DatabaseURLConnectionMatch.matches(saved: saved(), parsed: link))
    }

    @Test("A saved socket connection matches whatever its hidden host and port say")
    func socketIgnoresHiddenHost() throws {
        let connection = saved(socket: siteA, host: "db.internal", port: 3_307)
        #expect(DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed(socketURL(siteA))))
    }

    @Test("Type, database and user still have to agree on a socket link")
    func socketStillComparesTheRest() throws {
        let connection = saved(socket: siteA)
        let otherDatabase = try parsed(socketURL(siteA, database: "other"))
        let otherUser = try parsed(socketURL(siteA, user: "admin"))
        let mariadb = try parsed(socketURL(siteA, scheme: "mariadb"))

        #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: otherDatabase))
        #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: otherUser))
        #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: mariadb))
    }

    @Test("A TCP link still matches on host and an explicit port")
    func tcpMatchesHostAndPort() throws {
        let connection = saved(host: "db.example.com", port: 3_307)
        #expect(DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed("mysql://root@db.example.com:3307/local")))
        #expect(DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed("mysql://root@db.example.com/local")))
        #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed("mysql://root@db.example.com:3308/local")))
        #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed("mysql://root@other.example.com/local")))
    }

    @Test("A Redis link with a password opens only the server on its port", arguments: [
        "redis://:s3cret@localhost:6379", "redis://:s3cret@localhost", "rediss://:s3cret@localhost:6379"
    ])
    func redisPasswordKeepsToItsPort(url: String) throws {
        let link = try parsed(url)
        let own = DatabaseConnection(name: "", host: "localhost", port: 6_379, database: "", username: "", type: .redis)
        let neighbor = DatabaseConnection(name: "", host: "localhost", port: 6_380, database: "", username: "", type: .redis)
        #expect(DatabaseURLConnectionMatch.matches(saved: own, parsed: link))
        #expect(!DatabaseURLConnectionMatch.matches(saved: neighbor, parsed: link))
        #expect(DatabaseURLConnectionMatch.matches(saved: neighbor, parsed: try parsed("redis://localhost")))
    }

    @Test("A Redis link with a password opens no Sentinel or Cluster row, whose host and port are unused", arguments: [
        "sentinel", "cluster"
    ])
    func redisPasswordSkipsNodeLists(mode: String) throws {
        let row = DatabaseConnection(
            name: "", host: "localhost", port: 6_379, database: "", username: "", type: .redis,
            additionalFields: [RedisConnectionMode.fieldId: mode]
        )
        #expect(!DatabaseURLConnectionMatch.matches(saved: row, parsed: try parsed("redis://:s3cret@localhost:6379")))
    }

    @Test("A link with a password opens only the server on its port, written or not", arguments: [
        "mysql://root:pw@localhost:3306/local", "mysql://root:pw@localhost/local"
    ])
    func passwordKeepsToItsPort(url: String) throws {
        #expect(DatabaseURLConnectionMatch.matches(saved: saved(), parsed: try parsed(url)))
        #expect(!DatabaseURLConnectionMatch.matches(saved: saved(port: 3_307), parsed: try parsed(url)))
    }

    @Test("A link with a password skips a saved connection whose proxy picks the server")
    func passwordSkipsAProxiedRow() throws {
        let row = DatabaseConnection(
            name: "", host: "localhost", port: 5_432, database: "shop", username: "app", type: .postgresql,
            cloudSQLProxyMode: .inline(CloudSQLProxyConfiguration(instanceConnectionName: "shop:europe-west1:db"))
        )
        #expect(!DatabaseURLConnectionMatch.matches(saved: row, parsed: try parsed("postgresql://app:pw@localhost:5432/shop")))
        #expect(DatabaseURLConnectionMatch.matches(saved: row, parsed: try parsed("postgresql://app@localhost:5432/shop")))
    }

    @Test("A quack link through SSH opens only a Quack row through the same SSH server")
    func quackSSHLinkKeepsToItsServer() throws {
        func row(_ sshHost: String) -> DatabaseConnection {
            var ssh = SSHConfiguration()
            ssh.enabled = true
            ssh.host = sshHost
            ssh.username = "deploy"
            var row = quackRow()
            row.sshTunnelMode = .inline(ssh)
            return row
        }
        let link = try parsed("quack+ssh://deploy@one.example.com/quack.internal:9500/analytics")
        #expect(link.sshHost == "one.example.com")
        #expect(DatabaseURLConnectionMatch.matches(saved: row("one.example.com"), parsed: link))
        #expect(!DatabaseURLConnectionMatch.matches(saved: row("two.example.com"), parsed: link))
    }

    @Test("A link through SSH opens only a connection through the same SSH server")
    func sshLinkKeepsToItsServer() throws {
        func row(_ sshHost: String?, port: Int? = nil, username: String = "deploy") -> DatabaseConnection {
            var ssh = SSHConfiguration()
            ssh.enabled = sshHost != nil
            ssh.host = sshHost ?? ""
            ssh.port = port
            ssh.username = username
            return DatabaseConnection(
                name: "", host: "localhost", port: 3_306, database: "local", username: "root", type: .mysql, sshConfig: ssh
            )
        }
        let link = try parsed("mysql+ssh://deploy@one.example.com/root:pw@localhost/local")
        #expect(link.sshHost == "one.example.com")
        #expect(DatabaseURLConnectionMatch.matches(saved: row("one.example.com"), parsed: link))
        #expect(DatabaseURLConnectionMatch.matches(saved: row("one.example.com", port: 22), parsed: link))
        for other in [row("two.example.com"), row("one.example.com", port: 2_222), row("one.example.com", username: "admin"), row(nil)] {
            #expect(!DatabaseURLConnectionMatch.matches(saved: other, parsed: link))
        }

        let onPort = try parsed("mysql+ssh://deploy@one.example.com:2222/root:pw@localhost/local")
        #expect(DatabaseURLConnectionMatch.matches(saved: row("one.example.com", port: 2_222), parsed: onPort))
        #expect(!DatabaseURLConnectionMatch.matches(saved: row("one.example.com"), parsed: onPort))
    }

    private func apiRow(_ typeId: String, host: String = "localhost", database: String = "", _ fields: [String: String]) -> DatabaseConnection {
        DatabaseConnection(
            name: "", host: host, port: 0, database: database, username: "", type: DatabaseType(rawValue: typeId),
            additionalFields: fields
        )
    }

    @Test("A libsql or d1 link opens the saved connection whose own field names its server", arguments: [
        ("libsql://:tok@shop.example.com", "libSQL", ["databaseUrl": "https://shop.example.com"]),
        ("libsql://:tok@shop.example.com", "libSQL", ["databaseUrl": "libsql://shop.example.com/", "libsqlMode": "remote"]),
        ("libsql://:tok@shop.example.com:8443", "libSQL", ["databaseUrl": "https://shop.example.com:8443"]),
        ("libsql://shop.example.com", "libSQL", ["databaseUrl": "https://shop.example.com:8443"]),
        ("libsql://:tok@[::1]:8443", "libSQL", ["databaseUrl": "https://[::1]:8443"]),
        ("turso://:tok@shop.turso.io", "Turso", ["databaseUrl": "libsql://shop.turso.io"]),
        ("d1://:tok@abc123", "Cloudflare D1", ["cfAccountId": "abc123"])
    ])
    func ownFieldNamesTheServer(url: String, typeId: String, fields: [String: String]) throws {
        #expect(DatabaseURLConnectionMatch.matches(saved: apiRow(typeId, fields), parsed: try parsed(url)))
    }

    // Host keeps what the first pasted URL said, so a match on it would hand the link's token to the new server.
    @Test("A libsql or d1 link never opens a saved connection through a stale host", arguments: [
        ("libsql://:tok@old.example.com", "libSQL", "old.example.com", ["databaseUrl": "https://new.example.com"]),
        ("libsql://:tok@localhost", "libSQL", "localhost", ["databaseUrl": "https://shop.example.com"]),
        ("libsql://:tok@old.example.com", "libSQL", "old.example.com", ["libsqlMode": "local", "databaseUrl": "https://old.example.com"]),
        ("libsql://:tok@old.example.com", "libSQL", "old.example.com", ["databaseUrl": "http://old.example.com"]),
        ("libsql://:tok@old.example.com", "libSQL", "old.example.com", ["databaseUrl": "https://old.example.com:8443"]),
        ("d1://:tok@abc123", "Cloudflare D1", "abc123", ["cfAccountId": "def456"]),
        ("d1://:tok@localhost", "Cloudflare D1", "localhost", ["cfAccountId": "abc123"])
    ])
    func staleHostIsNoServer(url: String, typeId: String, host: String, fields: [String: String]) throws {
        #expect(!DatabaseURLConnectionMatch.matches(saved: apiRow(typeId, host: host, fields), parsed: try parsed(url)))
    }

    @Test("A d1 link opens only the saved connection to the database it names")
    func d1LinkComparesItsDatabase() throws {
        let link = try parsed("d1://:tok@abc123/shop")
        #expect(DatabaseURLConnectionMatch.matches(
            saved: apiRow("Cloudflare D1", database: "shop", ["cfAccountId": "abc123"]), parsed: link
        ))
        #expect(!DatabaseURLConnectionMatch.matches(
            saved: apiRow("Cloudflare D1", database: "blog", ["cfAccountId": "abc123"]), parsed: link
        ))
    }

    // The form saves a file connection with the default host and port, which a file URL never carries.
    @Test("A file link opens the saved connection to that file, whatever host the form stored")
    func fileLinkMatchesByPath() throws {
        let connection = DatabaseConnection(name: "Shop", database: "/path/to/shop.sqlite", type: .sqlite)
        #expect(connection.host == "localhost")

        #expect(DatabaseURLConnectionMatch.matches(
            saved: connection, parsed: try parsed("sqlite:///path/to/shop.sqlite?name=Elsewhere")
        ))
        #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed("sqlite:///path/to/other.sqlite")))
        #expect(!DatabaseURLConnectionMatch.matches(saved: connection, parsed: try parsed("duckdb:///path/to/shop.sqlite")))
    }

    // The local Database File of a Remote Database File row is a placeholder the form makes the user type.
    @Test("A file link never opens a saved connection that reads its file over SSH", arguments: [
        RemoteFileAccess.readOnlyCopy, .onServer
    ])
    func fileLinkSkipsRemoteFileRows(access: RemoteFileAccess) throws {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "prod-1"
        ssh.remoteFilePath = "/srv/app.db"
        ssh.remoteFileAccess = access
        let remote = DatabaseConnection(
            name: "Remote", database: "/path/to/shop.sqlite", type: .sqlite, sshTunnelMode: .inline(ssh)
        )
        #expect(!DatabaseURLConnectionMatch.matches(saved: remote, parsed: try parsed("sqlite:///path/to/shop.sqlite")))
    }

    @Test("A DuckDB file link matches the path in the DuckDB file field, and never a row in Remote mode")
    func duckDBFileLinkReadsItsField() throws {
        let link = try parsed("duckdb:///path/to/analytics.duckdb")
        let local = DatabaseConnection(
            name: "Local", database: "", type: .duckdb,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/path/to/analytics.duckdb"]
        )
        let legacy = DatabaseConnection(name: "Legacy", database: "/path/to/analytics.duckdb", type: .duckdb)
        let remote = DatabaseConnection(
            name: "Remote", database: "", type: .duckdb,
            additionalFields: ["duckdbMode": "remote", "duckdbHost": "quack.internal", "duckdbFilePath": "/path/to/analytics.duckdb"]
        )

        #expect(DatabaseURLConnectionMatch.matches(saved: local, parsed: link))
        #expect(DatabaseURLConnectionMatch.matches(saved: legacy, parsed: link))
        #expect(!DatabaseURLConnectionMatch.matches(saved: remote, parsed: link))
    }

    @Test("A file link opens only the saved connection to that spelling of its path, past the /private alias")
    func fileLinkMatchesByBytes() throws {
        let composed = DatabaseConnection(
            name: "Composed", database: "", type: .duckdb,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/tmp/caf\u{E9}.duckdb"]
        )

        #expect(DatabaseURLConnectionMatch.matches(saved: composed, parsed: try parsed("duckdb:///tmp/caf%C3%A9.duckdb")))
        #expect(DatabaseURLConnectionMatch.matches(
            saved: composed, parsed: try parsed("duckdb:///private/tmp/caf%C3%A9.duckdb")
        ))
        #expect(!DatabaseURLConnectionMatch.matches(saved: composed, parsed: try parsed("duckdb:///tmp/cafe%CC%81.duckdb")))
    }

    @Test("A relative file link opens the saved connection to the same relative path")
    func relativeFileLinkMatches() throws {
        let saved = DatabaseConnection(name: "Data", database: "data.db", type: .sqlite)

        #expect(DatabaseURLConnectionMatch.matches(saved: saved, parsed: try parsed("sqlite://data.db")))
        #expect(!DatabaseURLConnectionMatch.matches(saved: saved, parsed: try parsed("sqlite://other.db")))
        let prefixed = DatabaseConnection(name: "Archive", database: "md:archive.db", type: .sqlite)
        #expect(DatabaseURLConnectionMatch.matches(saved: prefixed, parsed: try parsed("sqlite://md%3Aarchive.db")))
    }

    @Test("An in-memory link opens a fresh database, never a saved in-memory connection")
    func inMemoryLinkMatchesNothing() throws {
        let memory = DatabaseConnection(name: "Scratch", database: ":memory:", type: .duckdb)

        #expect(!DatabaseURLConnectionMatch.matches(saved: memory, parsed: try parsed("duckdb://:memory:")))
    }

    @Test("A DuckDB file link never opens a MotherDuck row through the file path it kept from Local File")
    func duckDBFileLinkSkipsAHiddenFileField() throws {
        let motherDuck = DatabaseConnection(
            name: "MotherDuck", database: "", type: .duckdb,
            additionalFields: [
                "duckdbMode": "motherduck",
                "duckdbMotherDuckDatabase": "my_db",
                "duckdbFilePath": "/path/to/analytics.duckdb"
            ]
        )
        #expect(!DatabaseURLConnectionMatch.matches(saved: motherDuck, parsed: try parsed("duckdb:///path/to/analytics.duckdb")))
    }

    private func quackRow(_ fields: [String: String] = [:]) -> DatabaseConnection {
        DatabaseConnection(
            name: "Quack", database: "", type: .duckdb,
            additionalFields: [
                "duckdbMode": "remote",
                "duckdbHost": "quack.internal",
                "duckdbPort": "9500",
                "duckdbAlias": "analytics",
                "duckdbSSLMode": "verifyIdentity"
            ].merging(fields) { _, field in field }
        )
    }

    @Test("A quack link opens the saved Quack row with its server and alias, at its port or none, whatever TLS it asks", arguments: [
        "quack://quack.internal:9500/analytics",
        "quack://quack.internal:9500/analytics?sslmode=disable",
        "quack://quack.internal/analytics"
    ])
    func quackLinkMatchesItsServerFields(url: String) throws {
        #expect(DatabaseURLConnectionMatch.matches(saved: quackRow(), parsed: try parsed(url)))
    }

    @Test("A quack link naming another server, port or alias opens no saved Quack row", arguments: [
        "quack://other.internal:9500/analytics",
        "quack://quack.internal:9501/analytics",
        "quack://quack.internal:9500/other",
        "quack://quack.internal:9500",
        "quack://quack.internal:9494/analytics"
    ])
    func quackLinkSkipsAnotherServer(url: String) throws {
        #expect(!DatabaseURLConnectionMatch.matches(saved: quackRow(), parsed: try parsed(url)))
    }

    @Test("A quack link that names the default port opens a Quack row on the default port")
    func quackLinkWithTheDefaultPortMatchesTheDefault() throws {
        let row = quackRow(["duckdbPort": ""])
        #expect(DatabaseURLConnectionMatch.matches(saved: row, parsed: try parsed("quack://quack.internal:9494/analytics")))
    }

    @Test("A quack link with no alias opens a Quack row that kept the default one")
    func quackLinkWithoutAliasMatchesTheDefault() throws {
        let row = quackRow(["duckdbAlias": ""])
        #expect(DatabaseURLConnectionMatch.matches(saved: row, parsed: try parsed("quack://quack.internal:9500")))
        #expect(DatabaseURLConnectionMatch.matches(saved: row, parsed: try parsed("quack://quack.internal:9500/remotedb")))
    }

    @Test("A quack link never opens a Local File or MotherDuck row, even one whose placeholder host is the link's")
    func quackLinkSkipsRowsThatDialNoServer() throws {
        let link = try parsed("quack://localhost")
        let local = DatabaseConnection(name: "Local", database: "", type: .duckdb, additionalFields: ["duckdbMode": "local"])
        let motherDuck = DatabaseConnection(name: "MotherDuck", database: "", type: .duckdb, additionalFields: ["duckdbMode": "motherduck"])
        #expect(local.host == "localhost")
        #expect(!DatabaseURLConnectionMatch.matches(saved: local, parsed: link))
        #expect(!DatabaseURLConnectionMatch.matches(saved: motherDuck, parsed: link))
    }
}
