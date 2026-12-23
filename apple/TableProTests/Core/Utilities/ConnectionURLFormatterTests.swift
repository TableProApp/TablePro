//
//  ConnectionURLFormatterTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import TableProRedisCore
@testable import TableProSSHConfig
import Testing

@testable import TablePro

@MainActor
struct ConnectionURLFormatterTests {
    // MARK: - Basic URLs

    @Test("Basic MySQL URL")
    func testBasicMySQLURL() {
        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 3_306, database: "testdb",
            username: "root", type: .mysql, sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url == "mysql://root:pass@localhost/testdb")
    }

    // A type at the server its own editor fields name.
    private func reachable(_ type: DatabaseType) -> DatabaseConnection {
        DatabaseConnection(
            name: "", host: "db.example.com", port: type.defaultPort, database: type == .redis ? "" : "/shop",
            username: "app", type: type, sslConfig: SSLConfiguration(mode: type.defaultSSLMode),
            additionalFields: ["databaseUrl": "https://shop.turso.io", "cfAccountId": "abc123"]
        )
    }

    @Test("Every type that offers its URL gets the same type back from the parser")
    func offeredURLsComeBackAsTheirType() {
        let offered = PluginMetadataRegistry.shared.allRegisteredTypeIds()
            .map { reachable(DatabaseType(rawValue: $0)) }
            .filter { ConnectionURLFormatter.canFormat($0) }
        for conn in offered {
            let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("\(conn.type.rawValue) offers \(url), which the parser refuses")
                continue
            }
            #expect(parsed.type == conn.type, "\(conn.type.rawValue) offers \(url)")
        }
    }

    @Test("Only a type with a URL scheme of its own offers a URL")
    func typesWithoutASchemeOfferNoURL() {
        let registry = PluginMetadataRegistry.shared
        for id in registry.allRegisteredTypeIds() {
            let type = DatabaseType(rawValue: id)
            let hasScheme = registry.snapshot(for: type)?.urlSchemes.isEmpty == false
            #expect(ConnectionURLFormatter.canFormat(reachable(type)) == hasScheme, "\(id)")
        }
        #expect(!ConnectionURLFormatter.canFormat(reachable(.databend)))
        #expect(!ConnectionURLFormatter.canFormat(reachable(.dynamodb)))
        #expect(!ConnectionURLFormatter.canFormat(reachable(DatabaseType(rawValue: "SomeUninstalledPlugin"))))
    }

    @Test("A server kept in the driver's own field is the one the URL names", arguments: [
        ("libSQL", ["databaseUrl": "https://shop.example.com:8443"], "libsql://:token@shop.example.com:8443/"),
        ("Turso", ["databaseUrl": "libsql://shop-anna.turso.io"], "turso://:token@shop-anna.turso.io/"),
        ("Cloudflare D1", ["cfAccountId": "abc123"], "d1://:token@abc123/")
    ])
    func driverFieldServers(typeId: String, fields: [String: String], expected: String) {
        let conn = DatabaseConnection(name: "", host: "localhost", type: DatabaseType(rawValue: typeId), additionalFields: fields)

        #expect(ConnectionURLFormatter.canFormat(conn))
        #expect(ConnectionURLFormatter.format(conn, password: "token", sshPassword: nil).hasPrefix(expected))
    }

    @Test("A libSQL file, an address the URL can't carry and a missing one offer no URL")
    func unreachableDriverFieldServers() {
        let libSQL = DatabaseType(rawValue: "libSQL")
        let local = ["libsqlMode": "local", "libsqlFilePath": "/tmp/shop.db", "databaseUrl": "https://shop.example.com"]
        #expect(!ConnectionURLFormatter.canFormat(DatabaseConnection(name: "", type: libSQL, additionalFields: local)))
        for address in ["http://localhost:8080", "https://gateway.example.com/team/shop", ""] {
            let conn = DatabaseConnection(name: "", type: libSQL, additionalFields: ["databaseUrl": address])
            #expect(!ConnectionURLFormatter.canFormat(conn), "\(address)")
        }
        #expect(!ConnectionURLFormatter.canFormat(DatabaseConnection(name: "", type: DatabaseType(rawValue: "Cloudflare D1"))))
    }

    @Test("A file, a socket or a jump host behind SSH offers no URL, which would lead to another database")
    func sshRoutesOfferNoURL() {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.example.com"
        ssh.remoteFilePath = "/srv/shop.db"
        let remote = DatabaseConnection(name: "", database: "/tmp/old.db", type: .sqlite, sshConfig: ssh)

        #expect(!ConnectionURLFormatter.canFormat(remote))
        #expect(ConnectionURLFormatter.canFormat(DatabaseConnection(name: "", database: "/tmp/old.db", type: .sqlite)))

        ssh.remoteFilePath = ""
        var socket = DatabaseConnection(name: "", type: .mysql, sshConfig: ssh)
        #expect(ConnectionURLFormatter.canFormat(socket))
        socket.sshForwardUnixSocketPath = "/run/mysqld/mysqld.sock"
        #expect(!ConnectionURLFormatter.canFormat(socket))

        ssh.jumpHosts = [SSHJumpHost(host: "jump.example.com")]
        #expect(!ConnectionURLFormatter.canFormat(DatabaseConnection(name: "", type: .mysql, sshConfig: ssh)))
    }

    @Test("A tunnel that names the server itself offers no URL, which would name Host instead")
    func tunnelsOfferNoURL() {
        let tunneled = [
            DatabaseConnection(
                name: "", type: .postgresql, cloudflareTunnelMode: .inline(CloudflareConfiguration(accessHostname: "db.example.com"))
            ),
            DatabaseConnection(
                name: "", type: .postgresql,
                cloudSQLProxyMode: .inline(CloudSQLProxyConfiguration(instanceConnectionName: "shop:europe-west1:db"))
            ),
            DatabaseConnection(name: "", type: .postgresql, tunnelCommandMode: .inline(TunnelCommandConfiguration()))
        ]
        for conn in tunneled {
            #expect(!ConnectionURLFormatter.canFormat(conn), "\(conn.enabledTunnelKinds)")
        }
        #expect(ConnectionURLFormatter.canFormat(DatabaseConnection(name: "", type: .postgresql)))
    }

    @Test("Redis Sentinel and Cluster offer no URL, which would name a standalone server", arguments: [
        ("sentinel", false), ("cluster", false), ("standalone", true)
    ])
    func redisNodeListsOfferNoURL(mode: String, offered: Bool) {
        let conn = DatabaseConnection(name: "", type: .redis, additionalFields: [
            RedisConnectionMode.fieldId: mode, "redisSentinelHosts": "node.example.com:26379", "redisClusterHosts": "node.example.com:7000"
        ])
        #expect(ConnectionURLFormatter.canFormat(conn) == offered)
    }

    @Test("The default port stays in a URL whose TLS stands for another one")
    func defaultPortWithTLS() {
        for type in [DatabaseType.clickhouse, .trino] {
            let conn = DatabaseConnection(
                name: "", host: "db.example.com", port: type.defaultPort, type: type, sslConfig: SSLConfiguration(mode: .required)
            )
            let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("\(url) did not parse")
                continue
            }
            #expect(parsed.resolvedPort == type.defaultPort, "\(url)")
        }
    }

    @Test("A password with no username stays in the URL, directly and through SSH")
    func passwordWithoutUsername() throws {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.example.com"
        for config in [SSHConfiguration(), ssh] {
            let conn = DatabaseConnection(name: "", host: "cache", port: 6_379, username: "", type: .redis, sshConfig: config)
            let url = ConnectionURLFormatter.format(conn, password: "s3cret", sshPassword: nil)
            #expect(url.contains(":s3cret@cache/"), "\(url)")
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("\(url) did not parse")
                continue
            }
            #expect(parsed.password == "s3cret")
            #expect(parsed.username.isEmpty)
        }
    }

    @Test("Basic PostgreSQL URL")
    func testBasicPostgreSQLURL() {
        let conn = DatabaseConnection(
            name: "", host: "db.example.com", port: 5_432, database: "mydb",
            username: "admin", type: .postgresql, sslConfig: SSLConfiguration(mode: DatabaseType.postgresql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "secret", sshPassword: nil)
        #expect(url == "postgresql://admin:secret@db.example.com/mydb")
    }

    // MARK: - Port Handling

    @Test("Default port omitted for MySQL")
    func testDefaultPortOmittedMySQL() {
        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 3_306, database: "db",
            username: "root", type: .mysql, sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(!url.contains(":3306"))
        #expect(url == "mysql://root:pass@localhost/db")
    }

    @Test("Non-default port included for MySQL")
    func testNonDefaultPortIncludedMySQL() {
        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 3_307, database: "db",
            username: "root", type: .mysql, sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains(":3307"))
        #expect(url == "mysql://root:pass@localhost:3307/db")
    }

    @Test("Default port omitted for PostgreSQL")
    func testDefaultPortOmittedPostgreSQL() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 5_432, database: "db",
            username: "user", type: .postgresql
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(!url.contains(":5432"))
    }

    @Test("Default port omitted for MongoDB")
    func testDefaultPortOmittedMongoDB() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 27_017, database: "db",
            username: "user", type: .mongodb
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(!url.contains(":27017"))
        #expect(url == "mongodb://user:pass@host/db")
    }

    // MARK: - Credentials

    @Test("No credentials when username is empty")
    func testNoCredentialsWhenUsernameEmpty() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 3_306, database: "db",
            username: "", type: .mysql, sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "mysql://host/db")
    }

    @Test("Username without password")
    func testUsernameWithoutPassword() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 3_306, database: "db",
            username: "user", type: .mysql, sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "mysql://user@host/db")
    }

    @Test("Username with empty password")
    func testUsernameWithEmptyPassword() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 3_306, database: "db",
            username: "user", type: .mysql, sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "", sshPassword: nil)
        #expect(url == "mysql://user@host/db")
    }

    // MARK: - Special Characters

    @Test("Special characters in password are percent-encoded")
    func testSpecialCharsInPasswordEncoded() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 5_432, database: "db",
            username: "user", type: .postgresql, sslConfig: SSLConfiguration(mode: DatabaseType.postgresql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "p@ss#word", sshPassword: nil)
        #expect(url.contains("p%40ss%23word"))
        #expect(url == "postgresql://user:p%40ss%23word@host/db")
    }

    @Test("Special characters in username are percent-encoded")
    func testSpecialCharsInUsernameEncoded() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 5_432, database: "db",
            username: "user@domain", type: .postgresql
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("user%40domain"))
    }

    // MARK: - SQLite

    @Test("SQLite with absolute path")
    func testSQLiteAbsolutePath() {
        let conn = DatabaseConnection(
            name: "", host: "", port: 0, database: "/Users/me/data.db",
            username: "", type: .sqlite
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "sqlite:///Users/me/data.db")
    }

    @Test("SQLite with relative path")
    func testSQLiteRelativePath() {
        let conn = DatabaseConnection(
            name: "", host: "", port: 0, database: "data.db",
            username: "", type: .sqlite
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "sqlite://data.db")
    }

    @Test("A file name with a space, a ? or a % copies encoded and opens the same file")
    func testSQLitePathRoundTrips() throws {
        let conn = DatabaseConnection(
            name: "", host: "", port: 0, database: "/Users/me/My Shop?%.db",
            username: "", type: .sqlite
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "sqlite:///Users/me/My%20Shop%3F%25.db")
        #expect(try ConnectionURLParser.parse(url).get().database == "/Users/me/My Shop?%.db")
    }

    @Test("A file connection's name and color copy with it, as on every other scheme", arguments: [
        (DatabaseType.sqlite, "/Users/me/shop.sqlite", "sqlite:///Users/me/shop.sqlite?name=Shop+DB&statusColor=FF3B30"),
        (DatabaseType.beancount, "/Users/me/ledger.beancount",
         "beancount:///Users/me/ledger.beancount?name=Shop+DB&statusColor=FF3B30")
    ])
    func testFileConnectionCarriesItsName(type: DatabaseType, path: String, expected: String) throws {
        let conn = DatabaseConnection(name: "Shop DB", database: path, type: type, color: .red)
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == expected)
        let parsed = try ConnectionURLParser.parse(url).get()
        #expect(parsed.database == path)
        #expect(parsed.connectionName == "Shop DB")
    }

    // MARK: - SSH Tunnel

    @Test("SSH tunnel URL")
    func testSSHTunnelURL() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "sshhost"
        sshConfig.port = 1_234
        sshConfig.username = "sshuser"

        let conn = DatabaseConnection(
            name: "", host: "127.0.0.1", port: 3_306, database: "db",
            username: "dbuser", type: .mysql, sshConfig: sshConfig,
            sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "dbpass", sshPassword: nil)
        #expect(url == "mysql+ssh://sshuser@sshhost:1234/dbuser:dbpass@127.0.0.1/db")
    }

    @Test("SSH tunnel URL with SSH password")
    func testSSHTunnelURLWithSSHPassword() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "sshhost"
        sshConfig.port = 1_234
        sshConfig.username = "sshuser"

        let conn = DatabaseConnection(
            name: "", host: "127.0.0.1", port: 3_306, database: "db",
            username: "dbuser", type: .mysql, sshConfig: sshConfig,
            sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "dbpass", sshPassword: "sshpass")
        #expect(url == "mysql+ssh://sshuser:sshpass@sshhost:1234/dbuser:dbpass@127.0.0.1/db")
    }

    @Test("An SSH password stays when the SSH config names the user")
    func sshPasswordWithoutUsername() {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion"
        let conn = DatabaseConnection(name: "", host: "db", username: "app", type: .mysql, sshConfig: ssh)
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: "s3cret")
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.sshPassword == "s3cret")
        #expect(parsed.sshHost == "bastion")
    }

    @Test("SSH with default port omitted")
    func testSSHDefaultPortOmitted() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "sshhost"
        sshConfig.port = 22
        sshConfig.username = "sshuser"

        let conn = DatabaseConnection(
            name: "", host: "127.0.0.1", port: 3_306, database: "db",
            username: "dbuser", type: .mysql, sshConfig: sshConfig,
            sslConfig: SSLConfiguration(mode: DatabaseType.mysql.defaultSSLMode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "dbpass", sshPassword: nil)
        #expect(url == "mysql+ssh://sshuser@sshhost/dbuser:dbpass@127.0.0.1/db")
        #expect(!url.contains(":22"))
    }

    @Test("SSH with private key adds query param")
    func testSSHPrivateKey() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "sshhost"
        sshConfig.port = 22
        sshConfig.username = "root"
        sshConfig.authMethod = .privateKey

        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 3_306, database: "db",
            username: "user", type: .mysql, sshConfig: sshConfig
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("usePrivateKey=true"))
    }

    @Test("SSH with no auth adds query param")
    func testSSHNoAuth() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "sshhost"
        sshConfig.port = 22
        sshConfig.username = "root"
        sshConfig.authMethod = .none

        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 3_306, database: "db",
            username: "user", type: .mysql, sshConfig: sshConfig
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("sshNoAuth=true"))
    }

    // MARK: - SSL Mode

    @Test("SSL mode included in query string")
    func testSSLModeIncluded() {
        var sslConfig = SSLConfiguration()
        sslConfig.mode = .required

        let conn = DatabaseConnection(
            name: "", host: "host", port: 5_432, database: "db",
            username: "user", type: .postgresql, sslConfig: sslConfig
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("sslmode=require"))
    }

    @Test("SSL disabled produces no sslmode param where Disabled is the driver's default")
    func testSSLDisabledNoParam() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 27_017, database: "db",
            username: "user", type: .mongodb
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(!url.contains("sslmode"))
    }

    @Test("A Trino or Presto URL writes the schema after the catalog and imports back to both", arguments: [
        DatabaseType.trino, .presto,
    ])
    func catalogAndSchemaRoundTrip(type: DatabaseType) throws {
        var connection = DatabaseConnection(
            name: "", host: "coordinator.example.com", port: 8_080, database: "hive", username: "analyst", type: type
        )
        connection.additionalFields["trinoSchema"] = "web"
        let url = ConnectionURLFormatter.format(connection, password: nil, sshPassword: nil)
        #expect(url.hasPrefix("\(type == .trino ? "trino" : "presto")://analyst@coordinator.example.com/hive/web"))

        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.type == type)
        #expect(parsed.database == "hive")
        #expect(parsed.additionalFields["trinoSchema"] == "web")
    }

    @Test("SSL disabled is written out where the driver would otherwise pick another mode")
    func testSSLDisabledWrittenWhereNotTheDefault() {
        let postgres = DatabaseConnection(
            name: "", host: "host", port: 5_432, database: "db", username: "user", type: .postgresql
        )
        let trino = DatabaseConnection(
            name: "", host: "trino.example.com", port: 443, database: "hive", username: "analyst", type: .trino
        )
        let clickhouse = DatabaseConnection(
            name: "", host: "ch.example.com", port: 8_443, database: "default", username: "default", type: .clickhouse
        )
        let trinoPlain = DatabaseConnection(
            name: "", host: "trino.example.com", port: 8_080, database: "hive", username: "analyst", type: .trino
        )
        #expect(ConnectionURLFormatter.format(postgres, password: "", sshPassword: nil).contains("sslmode=disable"))
        #expect(ConnectionURLFormatter.format(trino, password: "", sshPassword: nil).contains("sslmode=disable"))
        #expect(ConnectionURLFormatter.format(clickhouse, password: "", sshPassword: nil).contains("sslmode=disable"))
        #expect(!ConnectionURLFormatter.format(trinoPlain, password: "", sshPassword: nil).contains("sslmode"))
    }

    @Test("A mode the URL would resolve to anyway is left out")
    func testDefaultModeIsOmitted() {
        let postgres = DatabaseConnection(
            name: "", host: "host", port: 5_432, database: "db", username: "user", type: .postgresql,
            sslConfig: SSLConfiguration(mode: .preferred)
        )
        let trino = DatabaseConnection(
            name: "", host: "trino.example.com", port: 8_080, database: "hive", username: "analyst", type: .trino,
            sslConfig: SSLConfiguration(mode: .disabled)
        )
        #expect(!ConnectionURLFormatter.format(postgres, password: "", sshPassword: nil).contains("sslmode"))
        #expect(!ConnectionURLFormatter.format(trino, password: "", sshPassword: nil).contains("sslmode"))
    }

    @Test("On a port that implies TLS the mode is always written, for clients that do not read the port")
    func testModeOnTLSPortIsWritten() throws {
        for mode in [SSLMode.verifyIdentity, .disabled] {
            let trino = DatabaseConnection(
                name: "", host: "trino.example.com", port: 443, database: "hive", username: "analyst", type: .trino,
                sslConfig: SSLConfiguration(mode: mode)
            )
            let url = ConnectionURLFormatter.format(trino, password: "", sshPassword: nil)
            #expect(url.contains(mode == .disabled ? "sslmode=disable" : "sslmode=verify-full"), "\(url)")
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("Could not parse \(url)")
                continue
            }
            #expect(parsed.sslModeResolution.mode == mode)
        }
    }

    @Test("A copied URL keeps the SSL mode when it is opened again")
    func testSSLModeRoundTrips() {
        for mode in [SSLMode.disabled, .preferred, .required] {
            for type in [DatabaseType.postgresql, .mysql] {
                expectRoundTrip(mode: mode, type: type)
            }
        }
    }

    private func expectRoundTrip(mode: SSLMode, type: DatabaseType) {
        let conn = DatabaseConnection(
            name: "", host: "db.example.com", port: type.defaultPort, database: "app",
            username: "user", type: type, sslConfig: SSLConfiguration(mode: mode)
        )
        let url = ConnectionURLFormatter.format(conn, password: "", sshPassword: nil)
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(TransientConnectionFactory.build(from: parsed).sslConfig.mode == mode, "\(url)")
    }

    @Test("A copied etcd URL keeps the TLS Mode its driver reads when it is opened again")
    func etcdTLSModeRoundTrips() {
        for tlsMode in ["Required", "VerifyCA", "VerifyIdentity", "Disabled"] {
            let conn = DatabaseConnection(
                name: "", host: "etcd.example.com", port: 2_379, database: "", username: "root", type: .etcd,
                sslConfig: SSLConfiguration(mode: .disabled), additionalFields: ["etcdTlsMode": tlsMode]
            )
            let url = ConnectionURLFormatter.format(conn, password: "", sshPassword: nil)
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("\(url) did not parse")
                continue
            }
            #expect(parsed.additionalFields["etcdTlsMode"] == tlsMode, "\(url)")
        }
    }

    @Test("An etcd URL never carries the generic SSL Mode its driver ignores")
    func etcdURLIgnoresTheGenericSSLMode() {
        let conn = DatabaseConnection(
            name: "", host: "etcd.example.com", port: 2_379, database: "", username: "root", type: .etcd,
            sslConfig: SSLConfiguration(mode: .verifyIdentity), additionalFields: ["etcdTlsMode": "Disabled"]
        )
        let url = ConnectionURLFormatter.format(conn, password: "", sshPassword: nil)
        #expect(!url.contains("sslmode"), "\(url)")
    }

    // MARK: - Connection Name

    @Test("Connection name in query string")
    func testConnectionNameInQuery() {
        let conn = DatabaseConnection(
            name: "My Connection", host: "host", port: 3_306, database: "db",
            username: "user", type: .mysql
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("name=My+Connection"))
    }

    // MARK: - Round-trip

    @Test("Round-trip: format then parse preserves fields")
    func testRoundTrip() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "jumpbox.example.com"
        sshConfig.port = 2_222
        sshConfig.username = "deploy"
        sshConfig.authMethod = .privateKey

        var sslConfig = SSLConfiguration()
        sslConfig.mode = .required

        let original = DatabaseConnection(
            name: "Production DB", host: "10.0.0.5", port: 5_433, database: "appdb",
            username: "admin", type: .postgresql, sshConfig: sshConfig, sslConfig: sslConfig
        )
        let password = "s3cret"

        let url = ConnectionURLFormatter.format(original, password: password, sshPassword: nil)
        let parseResult = ConnectionURLParser.parse(url)

        guard case .success(let parsed) = parseResult else {
            Issue.record("Expected successful parse of formatted URL: \(url)")
            return
        }

        #expect(parsed.type == .postgresql)
        #expect(parsed.host == "10.0.0.5")
        #expect(parsed.port == 5_433)
        #expect(parsed.database == "appdb")
        #expect(parsed.username == "admin")
        #expect(parsed.password == password)
        #expect(parsed.sshHost == "jumpbox.example.com")
        #expect(parsed.sshPort == 2_222)
        #expect(parsed.sshUsername == "deploy")
        #expect(parsed.usePrivateKey == true)
        #expect(parsed.sslMode == .required)
        #expect(parsed.connectionName == "Production DB")
    }

    @Test("Round-trip with SSH password")
    func testRoundTripWithSSHPassword() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "jumpbox.example.com"
        sshConfig.port = 2_222
        sshConfig.username = "deploy"

        let original = DatabaseConnection(
            name: "Test", host: "10.0.0.5", port: 5_433, database: "appdb",
            username: "admin", type: .postgresql, sshConfig: sshConfig
        )
        let password = "s3cret"
        let sshPassword = "sshpass"

        let url = ConnectionURLFormatter.format(original, password: password, sshPassword: sshPassword)
        let parseResult = ConnectionURLParser.parse(url)

        guard case .success(let parsed) = parseResult else {
            Issue.record("Expected successful parse"); return
        }

        #expect(parsed.sshUsername == "deploy")
        #expect(parsed.sshPassword == "sshpass")
        #expect(parsed.username == "admin")
        #expect(parsed.password == password)
    }

    // MARK: - MariaDB

    @Test("MariaDB uses mariadb scheme")
    func testMariaDBScheme() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 3_306, database: "db",
            username: "root", type: .mariadb
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.hasPrefix("mariadb://"))
    }

    @Test("SSH Agent connection formats useSSHAgent=true")
    func testSSHAgentConnectionFormat() {
        let sshConfig = SSHConfiguration(
            enabled: true, host: "jump.example.com", port: 22,
            username: "admin", authMethod: .sshAgent
        )
        let conn = DatabaseConnection(
            name: "Test", host: "127.0.0.1", port: 3_306, database: "mydb",
            username: "root", type: .mysql, sshConfig: sshConfig
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("useSSHAgent=true"))
        #expect(!url.contains("usePrivateKey"))
        #expect(!url.contains("agentSocket"))
    }

    @Test("SSH Agent with custom socket formats agentSocket")
    func testSSHAgentWithCustomSocket() {
        let sshConfig = SSHConfiguration(
            enabled: true, host: "jump.example.com", port: 22,
            username: "admin", authMethod: .sshAgent,
            agentSocketPath: SSHAgentSocketOption.onePasswordSocketPath
        )
        let conn = DatabaseConnection(
            name: "Test", host: "127.0.0.1", port: 3_306, database: "mydb",
            username: "root", type: .mysql, sshConfig: sshConfig
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("useSSHAgent=true"))
        #expect(url.contains("agentSocket="))
        #expect(url.contains("Group%20Containers"))
        #expect(!url.contains("Group Containers"))
    }

    @Test("SSH Agent without custom socket omits agentSocket param")
    func testSSHAgentNoSocketOmitsParam() {
        let sshConfig = SSHConfiguration(
            enabled: true, host: "jump.example.com", port: 22,
            username: "admin", authMethod: .sshAgent
        )
        let conn = DatabaseConnection(
            name: "", host: "127.0.0.1", port: 3_306, database: "mydb",
            username: "root", type: .mysql, sshConfig: sshConfig
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("useSSHAgent=true"))
        #expect(!url.contains("agentSocket"))
    }

    // MARK: - Redis Database Index

    @Test("Redis URL includes database index")
    func testRedisURLIncludesDatabaseIndex() {
        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 6_379, database: "",
            username: "", type: .redis, redisDatabase: 3
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "redis://localhost/3")
    }

    @Test("Redis URL omits database index when zero")
    func testRedisURLOmitsDatabaseIndexWhenZero() {
        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 6_379, database: "",
            username: "", type: .redis, redisDatabase: 0
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "redis://localhost/")
    }

    @Test("Redis URL carries the Database Index field when no older index was saved")
    func redisURLCarriesTheDatabaseIndexField() {
        let conn = DatabaseConnection(
            name: "", host: "localhost", port: 6_379, database: "",
            username: "", type: .redis, additionalFields: ["redisDatabase": "4"]
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "redis://localhost/4")
    }

    @Test("Redis URL writes an index, never a database name the parser would refuse")
    func redisURLNeverWritesADatabaseName() {
        let named = DatabaseConnection(
            name: "", host: "localhost", port: 6_379, database: "cache",
            username: "", type: .redis
        )
        let prefixed = DatabaseConnection(
            name: "", host: "localhost", port: 6_379, database: "db4",
            username: "", type: .redis
        )
        #expect(ConnectionURLFormatter.format(named, password: nil, sshPassword: nil) == "redis://localhost/")
        #expect(ConnectionURLFormatter.format(prefixed, password: nil, sshPassword: nil) == "redis://localhost/4")
    }

    // MARK: - MongoDB Auth Params

    @Test("MongoDB URL includes authSource")
    func testMongoDBAuthSource() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 27_017, database: "mydb",
            username: "user", type: .mongodb, mongoAuthSource: "admin"
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("authSource=admin"))
    }

    @Test("MongoDB URL includes authMechanism")
    func testMongoDBAuthMechanism() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 27_017, database: "mydb",
            username: "user", type: .mongodb, mongoAuthMechanism: "SCRAM-SHA-256"
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("authMechanism=SCRAM-SHA-256"))
    }

    @Test("MongoDB URL includes replicaSet")
    func testMongoDBReplicaSet() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 27_017, database: "mydb",
            username: "user", type: .mongodb, mongoReplicaSet: "rs0"
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("replicaSet=rs0"))
    }

    // MARK: - MongoDB Multi-Host

    @Test("MongoDB URL uses multi-host from additionalFields")
    func testMongoDBMultiHost() {
        let conn = DatabaseConnection(
            name: "", host: "host1", port: 27_017, database: "mydb",
            username: "user", type: .mongodb,
            additionalFields: ["mongoHosts": "host1:27017,host2:27018,host3:27019"]
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("host1:27017,host2:27018,host3:27019"))
    }

    @Test("An SRV connection copies as a mongodb+srv URL with no port, and opens as SRV again")
    func mongoSrvRoundTrips() throws {
        let conn = DatabaseConnection(
            name: "", host: "cluster0.example.com", port: 27_017, database: "app",
            username: "user", type: .mongodb, mongoUseSrv: true
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url == "mongodb+srv://user:pass@cluster0.example.com/app")

        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(TransientConnectionFactory.build(from: parsed).mongoUseSrv)
    }

    @Test("A copied MongoDB URL keeps every option, encoded, and an opened one maps the UUID encoding to its field")
    func mongoOptionsRoundTrip() throws {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 27_017, database: "app", username: "user", type: .mongodb,
            additionalFields: [
                "mongoAuthSource": "$external", "mongoReadPreference": "nearest", "mongoWriteConcern": "majority",
                "mongoReplicaSet": "rs0", "mongoParam_appName": "My App+1;x", "mongoParam_REPLICASET": "other",
                "mongoUuidRepresentation": "javaLegacy"
            ]
        )
        let url = ConnectionURLFormatter.format(conn, password: "pass", sshPassword: nil)
        #expect(url.contains("authSource=%24external"))
        #expect(url.contains("readPreference=nearest"))
        #expect(url.contains("w=majority"))
        #expect(url.contains("appName=My%20App%2B1%3Bx"))
        #expect(url.contains("replicaSet=rs0"))
        #expect(!url.contains("REPLICASET"))
        #expect(!url.contains("mongoUseSrv"))

        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        let opened = TransientConnectionFactory.build(from: parsed)
        #expect(opened.mongoAuthSource == "$external")
        #expect(opened.additionalFields["mongoParam_appName"] == "My App+1;x")
        #expect(opened.additionalFields["mongoUuidRepresentation"] == "javaLegacy")
        #expect(opened.additionalFields["mongoParam_uuidRepresentation"] == nil)
    }

    @Test("A copied MongoDB URL leaves out a typed parameter the driver ignores beside a field")
    func mongoIgnoredParametersAreNotCopied() {
        let conn = DatabaseConnection(
            name: "", host: "host", port: 27_017, database: "app", username: "user", type: .mongodb,
            sslConfig: SSLConfiguration(mode: .verifyIdentity),
            additionalFields: [
                "mongoParam_AUTHSource": "other", "mongoParam_tls": "false", "mongoParam_sslAllowInvalidCertificates": "true",
                "mongoParam_tlsInsecure": "true", "mongoParam_uuidRepresentation": "javaLegacy", "mongoParam_appName": "x"
            ]
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        for ignored in ["AUTHSource", "tls=", "sslAllowInvalidCertificates", "tlsInsecure", "uuidRepresentation"] {
            #expect(!url.contains(ignored), "\(url)")
        }
        #expect(url.contains("appName=x"))
    }

    @Test("A connection name with a plus copies and opens as itself")
    func nameWithPlusRoundTrips() {
        let conn = DatabaseConnection(
            name: "C++ Shop & Co", host: "host", port: 5_432, database: "app", username: "user", type: .postgresql
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.connectionName == "C++ Shop & Co")
    }

    @Test("An SSH URL's MongoDB options are decoded once, as a standard URL's are")
    func mongoSSHURLDecodesOptions() throws {
        let url = "mongodb+ssh://me@bastion.example.com/u:p@10.0.0.5:27017/app"
            + "?authSource=%24external&authMechanism=MONGODB-X509&appName=a%26b"
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.authSource == "$external")
        #expect(parsed.mongoQueryParams["authMechanism"] == "MONGODB-X509")
        #expect(parsed.mongoQueryParams["appName"] == "a&b")
    }

    // MARK: - DuckDB

    @Test("DuckDB local mode formats a file URL from the file path field")
    func testDuckDBLocalURL() {
        let conn = DatabaseConnection(
            name: "", database: "", type: .duckdb,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/Users/me/analytics.duckdb"]
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "duckdb:///Users/me/analytics.duckdb")
    }

    @Test("DuckDB local mode falls back to the database path for legacy connections")
    func testDuckDBLocalLegacyURL() {
        let conn = DatabaseConnection(
            name: "", database: "/Users/me/legacy.duckdb", type: .duckdb
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "duckdb:///Users/me/legacy.duckdb")
    }

    @Test("DuckDB remote mode formats a quack URL that round-trips")
    func testDuckDBRemoteURL() {
        let conn = DatabaseConnection(
            name: "", database: "", type: .duckdb,
            additionalFields: [
                "duckdbMode": "remote",
                "duckdbHost": "myhost",
                "duckdbPort": "9495",
                "duckdbAlias": "remotedb"
            ]
        )
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "quack://myhost:9495/remotedb")

        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("Expected the formatted URL to parse"); return
        }
        #expect(parsed.type == .duckdb)
        #expect(parsed.host == "myhost")
        #expect(parsed.port == 9_495)
        #expect(parsed.database == "remotedb")
    }

    private func quackConnection(_ fields: [String: String] = [:], ssh: SSHConfiguration = SSHConfiguration()) -> DatabaseConnection {
        DatabaseConnection(
            name: "", host: "localhost", port: 9_494, database: "", type: .duckdb, sshConfig: ssh,
            sslConfig: SSLConfiguration(mode: .verifyIdentity),
            additionalFields: [
                "duckdbMode": "remote",
                "duckdbHost": "quack.internal",
                "duckdbPort": "9495",
                "duckdbAlias": "remotedb"
            ].merging(fields) { _, field in field }
        )
    }

    @Test("A copied quack URL keeps the SSL Mode the DuckDB driver reads when it is opened again")
    func quackSSLModeRoundTrips() {
        let cases: [(field: String, query: String)] = [
            ("disabled", "disable"),
            ("required", "require"),
            ("verifyIdentity", "verify-full")
        ]
        for (field, query) in cases {
            let url = ConnectionURLFormatter.format(
                quackConnection(["duckdbSSLMode": field]), password: nil, sshPassword: nil
            )
            #expect(url == "quack://quack.internal:9495/remotedb?sslmode=\(query)")
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("\(url) did not parse")
                continue
            }
            #expect(parsed.additionalFields["duckdbSSLMode"] == field, "\(url)")
            #expect(parsed.sslMode == nil, "\(url) set the built-in SSL Mode DuckDB never reads")
        }
    }

    @Test("Automatic copies with no TLS parameter, and a stored fingerprint it does not use stays out")
    func quackAutomaticCarriesNoTLSParameter() {
        let conn = quackConnection([
            "duckdbSSLMode": "automatic",
            "duckdbCertificateFingerprint": "EB:1C:00:8A"
        ])
        let url = ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil)
        #expect(url == "quack://quack.internal:9495/remotedb")
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.additionalFields["duckdbSSLMode"] == "automatic")
        #expect(parsed.additionalFields["duckdbCertificateFingerprint"] == nil)
    }

    @Test("A pinned certificate copies as ssl_fingerprint and opens again pinned, never as Automatic")
    func quackFingerprintRoundTrips() {
        let pin = "EB:1C:23:A0:60:D0:AD:A3:E7:7C:B7:4E:9A:E8:DE:84:84:BF:5A:96:9D:43:42:36:34:AB:EE:B4:5F:F8:24:8A"
        let url = ConnectionURLFormatter.format(
            quackConnection(["duckdbSSLMode": "verifyFingerprint", "duckdbCertificateFingerprint": pin]),
            password: nil, sshPassword: nil
        )
        #expect(url == "quack://quack.internal:9495/remotedb?ssl_fingerprint=\(pin)")
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.additionalFields["duckdbSSLMode"] == "verifyFingerprint")
        #expect(parsed.additionalFields["duckdbCertificateFingerprint"] == pin)
        #expect(parsed.sslMode == nil)
    }

    @Test("An alias holding a URL delimiter keeps its name and the SSL Mode after it", arguments: ["analysis#1", "a?b", "50%", "me@db"])
    func quackAliasWithDelimiterRoundTrips(alias: String) {
        for usesSSH in [false, true] {
            var sshConfig = SSHConfiguration()
            sshConfig.enabled = usesSSH
            sshConfig.host = "bastion.example.com"
            sshConfig.username = "deploy"
            let connection = quackConnection(
                ["duckdbAlias": alias, "duckdbSSLMode": "verifyFingerprint", "duckdbCertificateFingerprint": "AA:BB"],
                ssh: sshConfig
            )
            let url = ConnectionURLFormatter.format(connection, password: nil, sshPassword: nil)
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("\(url) did not parse")
                continue
            }
            #expect(parsed.database == alias, "\(url)")
            #expect(parsed.host == "quack.internal", "\(url)")
            #expect(parsed.additionalFields["duckdbSSLMode"] == "verifyFingerprint", "\(url) lost its pin")
            #expect(parsed.additionalFields["duckdbCertificateFingerprint"] == "AA:BB", "\(url)")
        }
    }

    @Test("An IPv6 DuckDB server keeps its address and port through a copy, direct and behind SSH", arguments: [
        ("2001:db8::1:9495", "9494"), ("2001:db8::1:9495", "9500"), ("::1", "9494")
    ])
    func quackIPv6RoundTrips(host: String, port: String) {
        for usesSSH in [false, true] {
            var sshConfig = SSHConfiguration()
            sshConfig.enabled = usesSSH
            sshConfig.host = "bastion.example.com"
            sshConfig.username = "deploy"
            let url = ConnectionURLFormatter.format(
                quackConnection(["duckdbHost": host, "duckdbPort": port], ssh: sshConfig),
                password: nil, sshPassword: nil
            )
            guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
                Issue.record("\(url) did not parse")
                continue
            }
            #expect(parsed.host == host, "\(url)")
            #expect((parsed.port ?? 9_494) == Int(port), "\(url)")
        }
    }

    @Test("An IPv6 host on a network type copies bracketed and reads back as the same server")
    func networkIPv6RoundTrips() {
        let connection = DatabaseConnection(name: "", host: "2001:db8::5", port: 5_433, database: "app", type: .postgresql)
        let url = ConnectionURLFormatter.format(connection, password: nil, sshPassword: nil)
        #expect(url.contains("[2001:db8::5]:5433"))
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.host == "2001:db8::5")
        #expect(parsed.port == 5_433)
    }

    @Test("A fingerprint that holds a separator is escaped, so it cannot add a parameter")
    func quackFingerprintIsEscaped() {
        let url = ConnectionURLFormatter.format(
            quackConnection(["duckdbSSLMode": "verifyFingerprint", "duckdbCertificateFingerprint": "AB&sslmode=disable"]),
            password: nil, sshPassword: nil
        )
        #expect(url == "quack://quack.internal:9495/remotedb?ssl_fingerprint=AB%26sslmode%3Ddisable")
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.additionalFields["duckdbSSLMode"] == "verifyFingerprint")
        #expect(parsed.additionalFields["duckdbCertificateFingerprint"] == "AB&sslmode=disable")
    }

    @Test("A pinned DuckDB Remote row behind SSH keeps its pin in the quack+ssh URL")
    func quackSSHURLKeepsFingerprint() {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.example.com"
        ssh.username = "deploy"
        let url = ConnectionURLFormatter.format(
            quackConnection(["duckdbSSLMode": "verifyFingerprint", "duckdbCertificateFingerprint": "AA:BB"], ssh: ssh),
            password: nil, sshPassword: nil
        )
        #expect(url.hasPrefix("quack+ssh://"))
        #expect(url.contains("ssl_fingerprint=AA:BB"))
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.additionalFields["duckdbSSLMode"] == "verifyFingerprint")
        #expect(parsed.additionalFields["duckdbCertificateFingerprint"] == "AA:BB")
    }

    @Test("A DuckDB Remote row behind SSH copies as a quack+ssh URL naming its own server, and round-trips")
    func quackSSHURLRoundTrips() {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.example.com"
        ssh.port = 2_222
        ssh.username = "deploy"

        let url = ConnectionURLFormatter.format(
            quackConnection(["duckdbSSLMode": "required"], ssh: ssh), password: nil, sshPassword: nil
        )
        #expect(url == "quack+ssh://deploy@bastion.example.com:2222/quack.internal:9495/remotedb?sslmode=require")

        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse"); return
        }
        #expect(parsed.type == .duckdb)
        #expect(parsed.host == "quack.internal")
        #expect(parsed.port == 9_495)
        #expect(parsed.database == "remotedb")
        #expect(parsed.sshHost == "bastion.example.com")
        #expect(parsed.sshPort == 2_222)
        #expect(parsed.sshUsername == "deploy")
        #expect(parsed.additionalFields["duckdbSSLMode"] == "required")
    }

    @Test("A DuckDB Local File row copies as its file whatever SSH server it still stores")
    func duckdbLocalIgnoresStoredSSH() {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.example.com"
        let conn = DatabaseConnection(
            name: "", database: "", type: .duckdb, sshConfig: ssh,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/Users/me/analytics.duckdb"]
        )
        #expect(ConnectionURLFormatter.format(conn, password: nil, sshPassword: nil) == "duckdb:///Users/me/analytics.duckdb")
    }

    @Test("A MotherDuck row copies as MotherDuck's own connection string, never its token or its hidden file", arguments: [
        ("my_db", "md:my_db"), ("", "md:"), ("  sample_data ", "md:sample_data")
    ])
    func motherDuckCopiesItsConnectionString(database: String, expected: String) {
        let conn = DatabaseConnection(
            name: "", database: "", type: .duckdb,
            additionalFields: [
                "duckdbMode": "motherduck",
                "duckdbMotherDuckDatabase": database,
                "duckdbMotherDuckToken": "md-token-123",
                "duckdbFilePath": "/Users/me/analytics.duckdb"
            ]
        )
        let url = ConnectionURLFormatter.format(conn, password: "pw", sshPassword: nil)
        #expect(url == expected)
        #expect(!url.contains("md-token-123"))
        #expect(!url.contains("analytics"))
    }

    // MARK: - Unix socket

    private func socketConnection(
        _ path: String,
        type: DatabaseType = .mysql,
        host: String = "db.internal",
        port: Int = 3_307
    ) -> DatabaseConnection {
        DatabaseConnection(
            name: "", host: host, port: port, database: "local", username: "root", type: type,
            sslConfig: SSLConfiguration(mode: type.defaultSSLMode),
            additionalFields: [MySQLLocalSocket.fieldKey: path]
        )
    }

    @Test("A socket connection copies as localhost, no port, and a percent-encoded socket")
    func socketConnectionURL() {
        let url = ConnectionURLFormatter.format(socketConnection("/tmp/mysql.sock"), password: "pw", sshPassword: nil)
        #expect(url == "mysql://root:pw@localhost/local?socket=%2Ftmp%2Fmysql.sock")
    }

    @Test(
        "A socket URL parses back to the same socket",
        arguments: [
            "/tmp/mysql.sock",
            "/Users/me/Library/Application Support/Local/run/ab12/mysql/mysqld.sock",
            "/tmp/a+b&c=d.sock",
            "/tmp/(x).sock"
        ]
    )
    func socketRoundTrip(_ path: String) throws {
        for type in [DatabaseType.mysql, .mariadb] {
            let url = ConnectionURLFormatter.format(socketConnection(path, type: type), password: nil, sshPassword: nil)
            let parsed = try ConnectionURLParser.parse(url).get()
            #expect(parsed.type == type)
            #expect(parsed.localSocketPath == path)
            #expect(parsed.host == "localhost")
            #expect(parsed.database == "local")
            #expect(parsed.username == "root")
        }
    }

    @Test(
        "A database name with URL delimiters keeps its socket and parses back",
        arguments: ["shop#archive", "a?b", "100%", "my db", "a/b"]
    )
    func socketWithDelimitersInDatabase(_ database: String) throws {
        var connection = socketConnection("/tmp/mysql.sock")
        connection.database = database
        let url = ConnectionURLFormatter.format(connection, password: nil, sshPassword: nil)
        let parsed = try ConnectionURLParser.parse(url).get()
        #expect(parsed.database == database)
        #expect(parsed.localSocketPath == "/tmp/mysql.sock")
    }

    @Test("A socket connection under an SSH tunnel copies the tunnel, not the socket")
    func socketUnderTunnelIsNotWritten() {
        var connection = socketConnection("/tmp/mysql.sock")
        connection.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "bastion.example.com"))
        let url = ConnectionURLFormatter.format(connection, password: nil, sshPassword: nil)
        #expect(url.hasPrefix("mysql+ssh://bastion.example.com/root@db.internal:3307/local"))
        #expect(!url.contains("socket"))
    }

    @Test("A socket field on an engine without a socket mode is not written")
    func socketOnOtherEngineIsNotWritten() {
        let connection = socketConnection("/tmp/mysql.sock", type: .redshift, host: "db.example.com", port: 5_439)
        let url = ConnectionURLFormatter.format(connection, password: nil, sshPassword: nil)
        #expect(url == "redshift://root@db.example.com/local")
    }
}
