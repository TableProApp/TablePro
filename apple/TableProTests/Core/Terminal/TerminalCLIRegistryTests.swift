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
        #expect(TerminalCLIRegistry.entry(for: .mongodb)?.clients.map(\.name) == ["mongosh"])
        #expect(TerminalCLIRegistry.entry(for: .clickhouse)?.clients.map(\.name) == ["clickhouse-client", "clickhouse"])
        #expect(TerminalCLIRegistry.entry(for: .mssql)?.clients.map(\.name) == ["sqlcmd"])
        #expect(TerminalCLIRegistry.entry(for: .oracle)?.clients.map(\.name) == ["sqlplus"])
        #expect(TerminalCLIRegistry.entry(for: .cassandra) == nil)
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
        #expect(TerminalCLIRegistry.sqlcmd.flavour == .goSqlcmd)
    }

    @Test("Menu titles come from a closed set, never interpolated")
    func closedTitles() {
        #expect(TerminalCLIRegistry.openTitle(for: TerminalCLIRegistry.psql) == String(localized: "Open in psql"))
        #expect(TerminalCLIRegistry.openTitle(for: TerminalCLIRegistry.redisCli) == String(localized: "Open in redis-cli"))
        #expect(TerminalCLIRegistry.openTitle(for: TerminalCLIRegistry.sqlplus) == String(localized: "Open in sqlplus"))
        #expect(TerminalCLIRegistry.openTitle(for: nil) == String(localized: "Open in Command-Line Client"))
        #expect(TerminalCLIRegistry.exitedTitle(for: nil) == String(localized: "Shell Exited"))
        #expect(TerminalCLIRegistry.runFileTitle(for: TerminalCLIRegistry.psql) == String(localized: "Run File in psql"))
        #expect(TerminalCLIRegistry.runFileTitle(for: nil) == String(localized: "Run File in Command-Line Client"))
    }

    @Test("Every engine with a client runs a file but Redis, and each of those clients has its own Run File title")
    func fileEngines() throws {
        let types: [DatabaseType] = [.postgresql, .mysql, .mariadb, .sqlite, .redis, .mongodb, .clickhouse, .mssql, .oracle]
        var titles: Set<String> = []
        for type in types {
            let entry = try #require(TerminalCLIRegistry.entry(for: type, serverVersion: nil))
            #expect(TerminalCLIRegistry.runsFiles(entry.engine) == (type != .redis), "\(type.rawValue)")
            if type != .redis {
                titles.formUnion(entry.clients.map { TerminalCLIRegistry.runFileTitle(for: $0) })
            }
        }
        #expect(titles.count == 9)
        #expect(!titles.contains(TerminalCLIRegistry.runFileTitle(for: nil)))
    }

    @Test("A file goes to the client as typed with the tab's schema, and Oracle's last statement gets its ending")
    func scripts() {
        let typed = "SELECT ';' -- ;"
        let postgres = TerminalCLIRegistry.script(typed, engine: .postgres, schema: "sales")
        #expect(postgres == TerminalCliScript(sql: typed, database: nil, schema: "sales"))
        #expect(TerminalCLIRegistry.script(typed, engine: .mySql, schema: "").schema == nil)
        #expect(TerminalCLIRegistry.script("SELECT 1 FROM dual", engine: .oracle, schema: "HR").sql == "SELECT 1 FROM dual\n;\n")
    }

    @Test("Each tunnel maps to the core's route, and a remote SQLite session to a remote file no client reaches")
    func routes() {
        #expect(TerminalCLIRegistry.route(for: []) == .direct)
        #expect(TerminalCLIRegistry.route(for: [.ssh]) == .sshTunnel)
        #expect(TerminalCLIRegistry.route(for: [.socksProxy]) == .socks)
        #expect(TerminalCLIRegistry.route(for: [.cloudSQLProxy]) == .cloudSql)
        #expect(TerminalCLIRegistry.route(for: [.cloudflare]) == .cloudflare)
        #expect(TerminalCLIRegistry.route(for: [.tunnelCommand]) == .tunnelCommand)
        #expect(TerminalCLIRegistry.route(for: [.remoteFile]) == .remoteFile)
        #expect(TerminalCLIRegistry.route(for: [.remoteDatabaseSession]) == .remoteFile)
    }

    @Test("Through a tunnel the client dials its relay and keeps the server's name and port, as the driver does")
    func relayedTarget() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        connection.host = "db.internal"
        connection.port = 6432
        connection.sslConfig = SSLConfiguration(mode: .verifyIdentity)
        var tunnelled = session(connection)
        tunnelled.effectiveConnection = DatabaseManager.shared.tunneledConnection(from: connection, localPort: 61_000)

        let target = TerminalCLIRegistry.target(for: tunnelled, engine: .postgres)

        #expect(target.host == "db.internal")
        #expect(target.port == 6432)
        #expect(target.relayPort == 61_000)
        #expect(target.tls.mode == .verifyFull)
        #expect(throws: Never.self) { try terminalCliCheck(target: target, flavour: .unidentified) }

        var unnamed = connection
        unnamed.host = ""
        tunnelled.effectiveConnection = DatabaseManager.shared.tunneledConnection(from: unnamed, localPort: 61_000)
        #expect(TerminalCLIRegistry.target(for: tunnelled, engine: .postgres).host == "127.0.0.1")
    }

    @Test("A saved field naming a tunnel's server makes no relay: only the connect's own tunnel does")
    func savedRelayFieldsAreIgnored() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        connection.host = "127.0.0.1"
        connection.additionalFields[DatabaseConnection.preTunnelHostKey] = "db.internal"
        connection.additionalFields[DatabaseConnection.preTunnelPortKey] = "5432"

        let target = TerminalCLIRegistry.target(for: session(connection), engine: .postgres)

        #expect(target.relayPort == nil)
        #expect(target.host == "127.0.0.1")
    }

    @Test("A launch's relay holds while the session is live on the same port, and a direct launch has none to lose")
    func relayHolds() {
        let connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        var tunnelled = session(connection)
        tunnelled.effectiveConnection = DatabaseManager.shared.tunneledConnection(from: connection, localPort: 61_000)
        #expect(TerminalCLIRegistry.relayPort(of: tunnelled) == 61_000)
        #expect(TerminalCLIRegistry.relayHolds(61_000, in: tunnelled))

        var rebuilt = tunnelled
        rebuilt.effectiveConnection = DatabaseManager.shared.tunneledConnection(from: connection, localPort: 61_001)
        var recovering = tunnelled
        recovering.recovery = ConnectionRecoveryProgress(attempt: 1, cause: "SSH tunnel disconnected.")
        var unsure = tunnelled
        unsure.liveness = .recovering
        var gone = tunnelled
        gone.effectiveConnection = nil
        for moved in [rebuilt, recovering, unsure, gone] {
            #expect(!TerminalCLIRegistry.relayHolds(61_000, in: moved))
        }
        #expect(TerminalCLIRegistry.relayHolds(nil, in: unsure))
        #expect(TerminalCLIRegistry.relayPort(of: session(connection)) == nil)
    }

    @Test("A launch is admitted on the driver and relay it began on, and never while a disconnect tears them down")
    func launchAdmission() {
        let manager = DatabaseManager()
        let connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        var tunnelled = session(connection)
        tunnelled.effectiveConnection = DatabaseManager.shared.tunneledConnection(from: connection, localPort: 61_000)
        manager.injectSession(tunnelled, for: connection.id)
        defer { manager.removeSession(for: connection.id) }
        let generation = tunnelled.driverGeneration

        #expect(manager.admitsTerminalLaunch(connectionId: connection.id, generation: generation, relayPort: 61_000))
        #expect(!manager.admitsTerminalLaunch(connectionId: connection.id, generation: UUID(), relayPort: 61_000))
        #expect(!manager.admitsTerminalLaunch(connectionId: connection.id, generation: generation, relayPort: 61_001))
        #expect(!manager.admitsTerminalLaunch(connectionId: UUID(), generation: generation, relayPort: nil))

        manager.disconnectsInFlight.insert(connection.id)
        #expect(!manager.admitsTerminalLaunch(connectionId: connection.id, generation: generation, relayPort: 61_000))
        #expect(!manager.admitsTerminalLaunch(connectionId: connection.id, generation: generation, relayPort: nil))
    }

    @Test("A relayed MySQL-family client keeps Verify CA and loses Verify Identity, which checks a name it cannot")
    func relayedMySQLModes() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .mysql)
        connection.host = "db.internal"
        var tunnelled = session(connection)
        for (mode, allowed) in [(SSLMode.verifyCa, true), (.verifyIdentity, false)] {
            connection.sslConfig = SSLConfiguration(mode: mode, caCertificatePath: "/tmp/ca.pem")
            tunnelled.effectiveConnection = DatabaseManager.shared.tunneledConnection(from: connection, localPort: 61_000)
            let target = TerminalCLIRegistry.target(for: tunnelled, engine: .mySql)
            for flavour in [TerminalCliFlavour.mySql, .mariaDb] {
                #expect(((try? terminalCliCheck(target: target, flavour: flavour)) != nil) == allowed, "\(mode) \(flavour)")
            }
        }
    }

    private func session(_ connection: DatabaseConnection, browsing database: String? = nil) -> ConnectionSession {
        var session = ConnectionSession(connection: connection)
        session.status = .connected
        session.browseDatabase = database
        return session
    }

    @Test("The target carries the dialed endpoint, the TLS mode and its files")
    func target() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        connection.host = "db.test"
        connection.port = 6432
        connection.username = "tp"
        connection.sslConfig = SSLConfiguration(mode: .verifyIdentity, caCertificatePath: "/tmp/ca.pem")
        let target = TerminalCLIRegistry.target(for: session(connection), engine: .postgres)

        #expect(target.host == "db.test")
        #expect(target.port == 6432)
        #expect(target.database == "shop")
        #expect(target.user == "tp")
        #expect(target.tls.mode == .verifyFull)
        #expect(target.tls.caFile == "/tmp/ca.pem")
        #expect(target.tls.clientCert == nil)
        #expect(!TerminalCLILauncher.needsSystemRoots(target))
    }

    @Test("A database switched in place is the one the client opens")
    func browsedDatabase() {
        let connection = TestFixtures.makeConnection(database: "shop", type: .mysql)
        #expect(TerminalCLIRegistry.target(for: session(connection, browsing: "billing"), engine: .mySql).database == "billing")
    }

    @Test("The database the window shows wins over the session's, which another window or a switch under way moves")
    func shownDatabase() {
        let connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        let browsing = session(connection, browsing: "billing")
        #expect(TerminalCLIRegistry.target(for: browsing, engine: .postgres, database: "audit").database == "audit")
        #expect(TerminalCLIRegistry.target(for: browsing, engine: .postgres, database: "").database == "billing")
    }

    @Test("The saved name the window falls back to opens the database the session resolved it to")
    func shownSavedNameOpensTheResolvedOne() {
        let saved = TestFixtures.makeConnection(database: "${DB_NAME}", type: .postgresql)
        var resolved = saved
        resolved.database = "shop"
        var session = session(saved)
        session.effectiveConnection = resolved
        #expect(TerminalCLIRegistry.target(for: session, engine: .postgres, database: "${DB_NAME}").database == "shop")
    }

    @Test("psql keeps the roots libpq would read, and Verify CA gets no system roots, as the driver does")
    func psqlTrustRoots() {
        var connection = TestFixtures.makeConnection(type: .postgresql)
        connection.host = "db.test"
        connection.sslConfig = SSLConfiguration(mode: .verifyIdentity)
        let identity = TerminalCLIRegistry.target(for: session(connection), engine: .postgres)
        connection.sslConfig = SSLConfiguration(mode: .verifyCa)
        let authority = TerminalCLIRegistry.target(for: session(connection), engine: .postgres)
        let home = ["HOME": "/home/tp"]

        #expect(TerminalCLILauncher.needsSystemRoots(identity, environment: home, fileExists: { _ in false }))
        #expect(!TerminalCLILauncher.needsSystemRoots(identity, environment: home, fileExists: { _ in true }))
        #expect(!TerminalCLILauncher.needsSystemRoots(
            identity, environment: home.merging(["PGSSLROOTCERT": "/tmp/ca.pem"]) { $1 }, fileExists: { _ in false }
        ))
        #expect(!TerminalCLILauncher.needsSystemRoots(authority, environment: home, fileExists: { _ in false }))
    }

    @Test("A Redis index comes from the field, the database name or the browsed database, as the driver reads it")
    func redisIndex() {
        var connection = TestFixtures.makeConnection(database: "db7", type: .redis)
        connection.redisDatabase = nil
        #expect(TerminalCLIRegistry.target(for: session(connection), engine: .redis).redisDatabase == 7)
        #expect(TerminalCLIRegistry.target(for: session(connection, browsing: "3"), engine: .redis).redisDatabase == 3)
    }

    @Test("Redis Sentinel and Cluster get no client, since one endpoint cannot follow their routing")
    func redisTopologies() {
        var connection = TestFixtures.makeConnection(type: .redis)
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) != nil)
        connection.additionalFields["redisMode"] = "sentinel"
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) == nil)
        connection.additionalFields["redisMode"] = "cluster"
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) == nil)
    }

    @Test("A Kerberos sign-in that requires GSS encryption gets no client, since psql's plan cannot keep that")
    func kerberosRequiringGSSEncryption() {
        var connection = TestFixtures.makeConnection(type: .postgresql)
        connection.additionalFields["awsAuth"] = KerberosAuthFields.method
        for mode in KerberosAuthFields.gssEncryptionModes {
            connection.additionalFields[KerberosAuthFields.gssEncryptionFieldId] = mode
            #expect((TerminalCLIRegistry.entry(for: connection, serverVersion: nil) == nil) == (mode == "require"), "\(mode)")
        }
        connection.additionalFields["awsAuth"] = nil
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) != nil)

        // A saved environment reference counts as what the connect resolved it to.
        var saved = TestFixtures.makeConnection(type: .postgresql)
        saved.additionalFields["awsAuth"] = KerberosAuthFields.method
        saved.additionalFields[KerberosAuthFields.gssEncryptionFieldId] = "${GSS_MODE}"
        var resolved = saved
        resolved.additionalFields[KerberosAuthFields.gssEncryptionFieldId] = "require"
        var connected = session(saved)
        #expect(TerminalCLIRegistry.entry(for: connected) != nil)
        connected.effectiveConnection = resolved
        #expect(TerminalCLIRegistry.entry(for: connected) == nil)
    }

    @Test("A verifying mode with no CA file of its own reads the system's roots")
    func systemRoots() {
        var connection = TestFixtures.makeConnection(type: .redis)
        connection.sslConfig = SSLConfiguration(mode: .verifyCa)
        connection.redisDatabase = 3
        let target = TerminalCLIRegistry.target(for: session(connection), engine: .redis)

        #expect(TerminalCLILauncher.needsSystemRoots(target))
        #expect(target.redisDatabase == 3)
    }

    @Test("MongoDB offers mongosh only for a SCRAM login")
    func mongoLogins() {
        var connection = TestFixtures.makeConnection(type: .mongodb)
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) != nil)
        connection.additionalFields["mongoAuthMechanism"] = "SCRAM-SHA-256"
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) != nil)
        for mechanism in ["MONGODB-X509", "MONGODB-AWS"] {
            connection.additionalFields["mongoAuthMechanism"] = mechanism
            #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) == nil, "\(mechanism)")
        }
    }

    @Test("A MongoDB host the driver reads apart reaches mongosh as its servers, and one it cannot is refused by code")
    func mongoHostField() throws {
        var connection = TestFixtures.makeConnection(database: "shop", type: .mongodb)
        connection.port = 27_017
        connection.host = " db1.test:27018, db2.test:27019 "

        var target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)

        #expect(target.host == "db1.test")
        #expect(target.port == 27_018)
        #expect(target.mongo?.moreHosts == [TerminalCliHost(host: "db2.test", port: 27_019)])
        #expect(throws: Never.self) { try terminalCliCheck(target: target, flavour: .unidentified) }

        connection.host = "[::1]:27018"
        target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)
        #expect(target.host == "::1")
        #expect(target.port == 27_018)
        #expect(target.mongo?.moreHosts == [])
        #expect(throws: Never.self) { try terminalCliCheck(target: target, flavour: .unidentified) }

        connection.host = "fe80::1"
        target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)
        #expect(target.host == "fe80::1")
        #expect(target.port == 27_017)

        connection.host = "db.test"
        connection.additionalFields["mongoHosts"] = "db1.test:27018"
        target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)
        #expect(target.host == "db1.test")
        #expect(target.port == 27_018)

        for unread in ["db1:notaport,db2", "[db-x]:27018", "db:0"] {
            connection.additionalFields["mongoHosts"] = unread
            #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) != nil, "\(unread)")
            target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)
            #expect(target.host == unread)
            #expect(refusalCode(target) == "cli.host_unsupported", "\(unread)")
        }
    }

    @Test("A seed list's host drops the port its SRV record gives, and TLS it forces on keeps no file of the disabled mode")
    func mongoSeedListHostAndTLS() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .mongodb)
        connection.host = "cluster0.example.net:27017"
        connection.mongoUseSrv = true
        connection.sslConfig = SSLConfiguration(
            mode: .disabled,
            caCertificatePath: "/old/ca.pem",
            clientCertificatePath: "/old/client.pem",
            clientKeyPath: "/old/client.key"
        )

        let target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)

        #expect(target.host == "cluster0.example.net")
        #expect(target.mongo?.seedList == true)
        #expect(target.tls.mode == .require)
        #expect(target.tls.caFile == nil)
        #expect(target.tls.clientCert == nil)
        #expect(target.tls.clientKey == nil)
        #expect(throws: Never.self) { try terminalCliCheck(target: target, flavour: .unidentified) }

        connection.sslConfig.mode = .verifyCa
        let verifying = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)
        #expect(verifying.tls.mode == .verifyCa)
        #expect(verifying.tls.caFile == "/old/ca.pem")
        #expect(verifying.tls.clientCert == "/old/client.pem")
    }

    private func refusalCode(_ target: TerminalCliTarget) -> String? {
        do {
            try terminalCliCheck(target: target, flavour: .unidentified)
            return nil
        } catch CoreError.Failed(let info) {
            return info.code
        } catch {
            return "\(error)"
        }
    }

    @Test("A MongoDB target carries the host list, the replica set and the auth database the driver names")
    func mongoTarget() throws {
        var connection = TestFixtures.makeConnection(database: "shop", type: .mongodb)
        connection.port = 27_017
        connection.additionalFields["mongoHosts"] = "db1.test:27018, db2.test, [::1]:27019"
        connection.additionalFields["mongoReplicaSet"] = "rs0"

        let target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)

        #expect(target.host == "db1.test")
        #expect(target.port == 27_018)
        let mongo = try #require(target.mongo)
        #expect(mongo.moreHosts == [TerminalCliHost(host: "db2.test", port: 27_017), TerminalCliHost(host: "::1", port: 27_019)])
        #expect(mongo.replicaSet == "rs0")
        #expect(mongo.authDatabase == "shop")
        #expect(!mongo.seedList)
        #expect(throws: Never.self) { try terminalCliCheck(target: target, flavour: .unidentified) }

        connection.additionalFields["mongoAuthSource"] = "users"
        #expect(TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb).mongo?.authDatabase == "users")
    }

    @Test("A MongoDB target carries the read preference, the write concern and the options typed with its URI")
    func mongoOptions() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .mongodb)
        connection.username = "app"
        connection.additionalFields["mongoAuthMechanism"] = "SCRAM-SHA-256"
        connection.additionalFields["mongoReadPreference"] = "secondary"
        connection.additionalFields["mongoWriteConcern"] = "majority"
        connection.additionalFields["mongoReplicaSet"] = "rs0"
        connection.additionalFields["mongoParam_directConnection"] = "true"
        connection.additionalFields["mongoParam_readPreference"] = "primary"
        connection.additionalFields["mongoParam_authSource"] = "other"

        let target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)

        #expect(target.mongo?.options == [
            TerminalCliMongoOption(name: "authMechanism", value: "SCRAM-SHA-256"),
            TerminalCliMongoOption(name: "readPreference", value: "secondary"),
            TerminalCliMongoOption(name: "w", value: "majority"),
            TerminalCliMongoOption(name: "directConnection", value: "true"),
        ])
    }

    @Test("A replica set member behind a tunnel is dialled alone, as the driver dials the forward")
    func mongoReplicaSetThroughTunnel() {
        var connection = TestFixtures.makeConnection(type: .mongodb)
        connection.additionalFields["mongoReplicaSet"] = "rs0"
        var relayed = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)
        relayed.relayPort = 61_000
        #expect((try? terminalCliCheck(target: relayed, flavour: .unidentified)) == nil)

        connection.additionalFields["mongoParam_directConnection"] = "true"
        relayed = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)
        relayed.relayPort = 61_000
        #expect(throws: Never.self) { try terminalCliCheck(target: relayed, flavour: .unidentified) }
    }

    @Test("A DNS seed list authenticates against admin and keeps TLS on, as the driver connects")
    func mongoSeedList() {
        var connection = TestFixtures.makeConnection(database: "shop", type: .mongodb)
        connection.host = "cluster0.example.mongodb.net"
        connection.sslConfig = SSLConfiguration(mode: .disabled)

        let target = TerminalCLIRegistry.target(for: session(connection), engine: .mongoDb)

        #expect(target.mongo?.seedList == true)
        #expect(target.mongo?.authDatabase == "admin")
        #expect(target.tls.mode == .require)
    }

    @Test("SQL Server offers sqlcmd only for a SQL login with a user")
    func sqlServerLogins() {
        var connection = TestFixtures.makeConnection(type: .mssql)
        connection.username = "sa"
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) != nil)
        connection.additionalFields["mssqlAuthMethod"] = "sql"
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) != nil)
        for method in ["windows", "entra"] {
            connection.additionalFields["mssqlAuthMethod"] = method
            #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) == nil, "\(method)")
        }
        connection.additionalFields["mssqlAuthMethod"] = nil
        connection.username = ""
        #expect(TerminalCLIRegistry.entry(for: connection, serverVersion: nil) == nil)
    }

    @Test("SQL Server's Preferred is the encryption its driver asks for on Disabled, and Verify CA is refused")
    func sqlServerModes() {
        var connection = TestFixtures.makeConnection(type: .mssql)
        connection.username = "sa"
        connection.sslConfig = SSLConfiguration(mode: .preferred)
        let preferred = TerminalCLIRegistry.target(for: session(connection), engine: .sqlServer)
        #expect(preferred.tls.mode == .disable)
        #expect(throws: Never.self) { try terminalCliCheck(target: preferred, flavour: .goSqlcmd) }

        connection.sslConfig = SSLConfiguration(mode: .verifyCa)
        let chainOnly = TerminalCLIRegistry.target(for: session(connection), engine: .sqlServer)
        #expect((try? terminalCliCheck(target: chainOnly, flavour: .goSqlcmd)) == nil)

        connection.sslConfig = SSLConfiguration(mode: .verifyIdentity)
        let systemRoots = TerminalCLIRegistry.target(for: session(connection), engine: .sqlServer)
        #expect(throws: Never.self) { try terminalCliCheck(target: systemRoots, flavour: .goSqlcmd) }
        connection.sslConfig = SSLConfiguration(mode: .verifyIdentity, caCertificatePath: "/tmp/ca.pem")
        let ownRoots = TerminalCLIRegistry.target(for: session(connection), engine: .sqlServer)
        #expect((try? terminalCliCheck(target: ownRoots, flavour: .goSqlcmd)) == nil)
    }

    @Test("An Oracle target names the SID or service the driver dials, the role and the network encryption")
    func oracleTarget() throws {
        var connection = TestFixtures.makeConnection(database: "FREE", type: .oracle)
        connection.username = "system"
        #expect(TerminalCLIRegistry.target(for: session(connection), engine: .oracle).database == "FREE")
        #expect(TerminalCLIRegistry.target(for: session(connection), engine: .oracle).oracle
            == TerminalCliOracle(sid: false, role: .normal, encryption: .accepted))

        connection.additionalFields["oracleConnectionType"] = "sid"
        connection.additionalFields["oracleSID"] = "ORCL"
        connection.additionalFields["oracleServiceName"] = "FREEPDB1"
        connection.additionalFields["oracleRole"] = "sysdba"
        connection.additionalFields["oracleNetworkEncryption"] = "required"
        let target = TerminalCLIRegistry.target(for: session(connection), engine: .oracle)

        #expect(target.database == "ORCL")
        #expect(target.oracle == TerminalCliOracle(sid: true, role: .sysDba, encryption: .required))
        #expect(throws: Never.self) { try terminalCliCheck(target: target, flavour: .unidentified) }

        connection.additionalFields["oracleConnectionType"] = "service"
        #expect(TerminalCLIRegistry.target(for: session(connection), engine: .oracle).database == "FREEPDB1")
    }
}
