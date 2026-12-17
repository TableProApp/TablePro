import Foundation
import TableProFFI
import TableProPluginKit
import TableProRedisCore

// Curated here rather than declared by each driver plugin, as NativeDumpRegistry is: which client opens a connection is
// a fact about tools on this Mac, and a DriverPlugin static for it would mean an ABI change and a re-release of every
// registry plugin for data no plugin produces. The core plans each client (core ADR 0133); this only names them.
enum TerminalCLIRegistry {
    struct Client: Equatable, Sendable {
        let name: String
        // What the name is taken for until its --version says otherwise, as the core's own offer assumes.
        let flavour: TerminalCliFlavour
    }

    struct Entry: Equatable, Sendable {
        let engine: TerminalCliEngine
        // First choice first.
        let clients: [Client]
        let family: ToolFamily
    }

    static let psql = Client(name: "psql", flavour: .unidentified)
    static let mysql = Client(name: "mysql", flavour: .mySql)
    static let mariadb = Client(name: "mariadb", flavour: .mariaDb)
    static let sqlite3 = Client(name: "sqlite3", flavour: .unidentified)
    static let redisCli = Client(name: "redis-cli", flavour: .unidentified)
    static let mongosh = Client(name: "mongosh", flavour: .unidentified)
    static let clickhouseClient = Client(name: "clickhouse-client", flavour: .unidentified)
    // ClickHouse's single binary, which the core runs as `clickhouse client`.
    static let clickhouse = Client(name: "clickhouse", flavour: .unidentified)
    static let sqlcmd = Client(name: "sqlcmd", flavour: .goSqlcmd)
    static let sqlplus = Client(name: "sqlplus", flavour: .unidentified)

    private static let allClients = [psql, mysql, mariadb, sqlite3, redisCli, mongosh, clickhouseClient, clickhouse, sqlcmd, sqlplus]

    // MySQL's driver serves both servers, so one that names itself MariaDB lists its own client first.
    static func entry(for type: DatabaseType, serverVersion: String? = nil) -> Entry? {
        switch type {
        case .postgresql:
            return Entry(engine: .postgres, clients: [psql], family: .postgres)
        case .mysql where serverVersion?.localizedCaseInsensitiveContains("mariadb") == true:
            return Entry(engine: .mariaDb, clients: [mariadb, mysql], family: .mySQL)
        case .mysql:
            return Entry(engine: .mySql, clients: [mysql, mariadb], family: .mySQL)
        case .mariadb:
            return Entry(engine: .mariaDb, clients: [mariadb, mysql], family: .mySQL)
        case .sqlite:
            return Entry(engine: .sqlite, clients: [sqlite3], family: .sqlite)
        case .redis:
            return Entry(engine: .redis, clients: [redisCli], family: .other)
        case .mongodb:
            return Entry(engine: .mongoDb, clients: [mongosh], family: .mongo)
        case .clickhouse:
            return Entry(engine: .clickHouse, clients: [clickhouseClient, clickhouse], family: .other)
        case .mssql:
            return Entry(engine: .sqlServer, clients: [sqlcmd], family: .other)
        case .oracle:
            return Entry(engine: .oracle, clients: [sqlplus], family: .other)
        default:
            return nil
        }
    }

    // Only a login each client makes from the user and password the app holds gets one: Redis Sentinel and Cluster
    // route through hosts the client cannot follow from one endpoint, psql's plan carries no GSS setting and a verifying
    // TLS mode turns GSS encryption off (core ADR 0136), and a MongoDB mechanism other than SCRAM and a SQL Server login
    // other than SQL authentication sign in another way. A MongoDB host the client cannot take is the core's to refuse.
    static func entry(for connection: DatabaseConnection, serverVersion: String?) -> Entry? {
        let fields = connection.additionalFields
        let found = entry(for: connection.type, serverVersion: serverVersion)
        switch found?.engine {
        case .redis where RedisConnectionMode.resolve(additionalFields: fields) != .standalone:
            return nil
        case .postgres where KerberosAuthFields.isSelected(in: fields)
            && fields[KerberosAuthFields.gssEncryptionFieldId] == "require":
            return nil
        case .mongoDb:
            guard connection.mongoAuthMechanism?.uppercased().hasPrefix("SCRAM-") ?? true else { return nil }
        case .sqlServer:
            guard (fields[sqlServerAuthMethod]?.nilIfEmpty ?? "sql") == "sql",
                  !connection.username.trimmingCharacters(in: .whitespaces).isEmpty
            else { return nil }
        default:
            break
        }
        return found
    }

    // The fields the connect resolved, since a saved one may hold an environment reference.
    static func entry(for session: ConnectionSession) -> Entry? {
        entry(for: session.effectiveConnection ?? session.connection, serverVersion: session.driver?.serverVersion)
    }

    static func client(named name: String) -> Client? {
        allClients.first { $0.name == name }
    }

    // A closed set, never interpolated: System Settings binds an App Shortcut to a menu item's exact title.
    static func openTitle(for client: Client?) -> String {
        switch client?.name {
        case "psql": String(localized: "Open in psql")
        case "mysql": String(localized: "Open in mysql")
        case "mariadb": String(localized: "Open in mariadb")
        case "sqlite3": String(localized: "Open in sqlite3")
        case "redis-cli": String(localized: "Open in redis-cli")
        case "mongosh": String(localized: "Open in mongosh")
        case "clickhouse-client": String(localized: "Open in clickhouse-client")
        case "clickhouse": String(localized: "Open in clickhouse")
        case "sqlcmd": String(localized: "Open in sqlcmd")
        case "sqlplus": String(localized: "Open in sqlplus")
        default: String(localized: "Open in Command-Line Client")
        }
    }

    // redis-cli reads commands only from the terminal, so it runs no file and has no title here.
    static func runFileTitle(for client: Client?) -> String {
        switch client?.name {
        case "psql": String(localized: "Run File in psql")
        case "mysql": String(localized: "Run File in mysql")
        case "mariadb": String(localized: "Run File in mariadb")
        case "sqlite3": String(localized: "Run File in sqlite3")
        case "mongosh": String(localized: "Run File in mongosh")
        case "clickhouse-client": String(localized: "Run File in clickhouse-client")
        case "clickhouse": String(localized: "Run File in clickhouse")
        case "sqlcmd": String(localized: "Run File in sqlcmd")
        case "sqlplus": String(localized: "Run File in sqlplus")
        default: String(localized: "Run File in Command-Line Client")
        }
    }

    static func runsFiles(_ engine: TerminalCliEngine) -> Bool {
        (try? terminalCliRunsFiles(engine: engine)) == true
    }

    static func exitedTitle(for client: Client?) -> String {
        switch client?.name {
        case "psql": String(localized: "psql Exited")
        case "mysql": String(localized: "mysql Exited")
        case "mariadb": String(localized: "mariadb Exited")
        case "sqlite3": String(localized: "sqlite3 Exited")
        case "redis-cli": String(localized: "redis-cli Exited")
        case "mongosh": String(localized: "mongosh Exited")
        case "clickhouse-client": String(localized: "clickhouse-client Exited")
        case "clickhouse": String(localized: "clickhouse Exited")
        case "sqlcmd": String(localized: "sqlcmd Exited")
        case "sqlplus": String(localized: "sqlplus Exited")
        default: String(localized: "Shell Exited")
        }
    }

    static func failureTitle(for client: Client) -> String {
        switch client.name {
        case "psql": String(localized: "Couldn't Open psql")
        case "mysql": String(localized: "Couldn't Open mysql")
        case "mariadb": String(localized: "Couldn't Open mariadb")
        case "sqlite3": String(localized: "Couldn't Open sqlite3")
        case "redis-cli": String(localized: "Couldn't Open redis-cli")
        case "mongosh": String(localized: "Couldn't Open mongosh")
        case "clickhouse-client": String(localized: "Couldn't Open clickhouse-client")
        case "clickhouse": String(localized: "Couldn't Open clickhouse")
        case "sqlcmd": String(localized: "Couldn't Open sqlcmd")
        case "sqlplus": String(localized: "Couldn't Open sqlplus")
        default: String(localized: "Couldn't Open the Command-Line Client")
        }
    }

    // The route the app dials the connection through. A tunnel or proxy reaches the server through the relay the app
    // holds on 127.0.0.1; a remote file and a remote SQLite session speak only the app's own transport.
    static func route(for kinds: [ConnectionTunnelKind]) -> TerminalCliRoute {
        guard let kind = kinds.first else { return .direct }
        switch kind {
        case .ssh: return .sshTunnel
        case .remoteFile, .remoteDatabaseSession: return .remoteFile
        case .cloudflare: return .cloudflare
        case .cloudSQLProxy: return .cloudSql
        case .socksProxy: return .socks
        case .tunnelCommand: return .tunnelCommand
        }
    }

    static func tlsMode(_ mode: SSLMode) -> TlsModeTag {
        switch mode {
        case .disabled: .disable
        case .preferred: .prefer
        case .required: .require
        case .verifyCa: .verifyCa
        case .verifyIdentity: .verifyFull
        }
    }

    // Only a tunnel this connect opened names the server behind it; buildEffectiveConnection clears a saved field.
    static func relayPort(of session: ConnectionSession) -> UInt16? {
        guard let connection = session.effectiveConnection, connection.preTunnelPort != nil else { return nil }
        return UInt16(exactly: connection.port)
    }

    // A redial rebuilds the relay on another port, so the old one names no server the app holds.
    static func relayHolds(_ port: UInt16?, in session: ConnectionSession) -> Bool {
        guard let port else { return true }
        return session.recovery == nil && session.liveness == .live && relayPort(of: session) == port
    }

    // The endpoint, transport and database the session reached: the server behind a tunnel's relay, else a local socket
    // before the TCP host; the TLS the driver negotiates, and the database or Redis index the window shows.
    @MainActor
    static func target(
        for session: ConnectionSession,
        engine: TerminalCliEngine,
        database shown: String? = nil
    ) -> TerminalCliTarget {
        let connection = session.effectiveConnection ?? session.connection
        let ssl = connection.transportSSLConfiguration
        var tls = TerminalCliTls(
            mode: tlsMode(ssl.mode),
            caFile: ssl.caCertificatePath.nilIfEmpty,
            clientCert: ssl.clientCertificatePath.nilIfEmpty,
            clientKey: ssl.clientKeyPath.nilIfEmpty,
            serverName: nil
        )
        // SQL Server's driver asks for the same encryption on Preferred as on Disabled (MSSQLSSLMapping).
        if engine == .sqlServer, tls.mode == .prefer {
            tls.mode = .disable
        }
        var host = connection.host
        var port = connection.port
        let relayPort = relayPort(of: session)
        if relayPort != nil, let serverPort = connection.preTunnelPort {
            // The client dials the relay and checks the name the driver checks through it (DriverConnectionConfig).
            host = connection.tunneledServerName ?? connection.host
            port = serverPort
        } else if let socket = connection.localSocketEndpoint {
            host = socket.path
            port = socket.port
        }
        // The window's own database comes first: another window's switch, or one still under way, moves the session's.
        // The saved name the window falls back to may hold an environment reference only the effective connection
        // resolved, so it stands for that one.
        let browsed: String?
        if let shown = shown?.nilIfEmpty {
            browsed = shown == session.connection.database ? connection.database : shown
        } else {
            browsed = session.browseDatabase
        }
        let database: String
        switch engine {
        case .sqlite: database = (connection.database as NSString).expandingTildeInPath
        case .redis: database = ""
        case .oracle: database = oracleIdentifier(connection)
        case .postgres, .mySql, .mariaDb, .mongoDb, .clickHouse, .sqlServer: database = browsed ?? connection.database
        }
        let redisIndex = browsed.flatMap(RedisDatabaseIndex.parse) ?? connection.redisDatabaseIndex
        var target = TerminalCliTarget(
            engine: engine,
            host: host,
            port: UInt16(clamping: port),
            database: database,
            user: ConnectionCredentialResolver.resolveUsername(for: connection),
            tls: tls,
            redisDatabase: engine == .redis ? UInt32(exactly: redisIndex) : nil,
            relayPort: relayPort
        )
        switch engine {
        case .mongoDb: applyMongo(connection, relayed: relayPort != nil, to: &target)
        case .oracle: target.oracle = oracle(connection)
        default: break
        }
        return target
    }
}

// MongoDB, SQL Server and Oracle settings the client takes, read as their drivers read them.
extension TerminalCLIRegistry {
    private static let mongoHostList = "mongoHosts"
    private static let sqlServerAuthMethod = "mssqlAuthMethod"

    private enum OracleField {
        static let connectionType = "oracleConnectionType"
        static let serviceName = "oracleServiceName"
        static let sid = "oracleSID"
        static let role = "oracleRole"
        static let networkEncryption = "oracleNetworkEncryption"
    }

    // Each `host[:port]` of the list, an IPv6 address bare or in brackets, as the plugin's MongoDBHostList reads it; nil
    // when one cannot be read.
    static func mongoHosts(_ raw: String, defaultPort: Int) -> [TerminalCliHost]? {
        let entries = raw.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        let hosts = entries.compactMap { mongoHost($0, defaultPort: defaultPort) }
        guard !hosts.isEmpty, hosts.count == entries.count else { return nil }
        return hosts
    }

    private static func mongoHost(_ entry: String, defaultPort: Int) -> TerminalCliHost? {
        var port = defaultPort
        let name: Substring
        if entry.hasPrefix("[") {
            guard let closing = entry.firstIndex(of: "]") else { return nil }
            name = entry[entry.index(after: entry.startIndex) ..< closing]
            let tail = entry[entry.index(after: closing)...]
            if !tail.isEmpty {
                guard tail.hasPrefix(":"), let explicit = Int(tail.dropFirst()) else { return nil }
                port = explicit
            }
            guard isMongoAddress(name) else { return nil }
        } else {
            let parts = entry.split(separator: ":", omittingEmptySubsequences: false)
            if parts.count > 2 {
                guard isMongoAddress(Substring(entry)) else { return nil }
                name = Substring(entry)
            } else {
                if parts.count == 2 {
                    guard let explicit = Int(parts[1]) else { return nil }
                    port = explicit
                }
                name = parts[0]
            }
        }
        guard !name.isEmpty, let wire = UInt16(exactly: port), wire > 0 else { return nil }
        return TerminalCliHost(host: String(name), port: wire)
    }

    private static func isMongoAddress(_ text: Substring) -> Bool {
        !text.isEmpty && text.unicodeScalars.allSatisfy { $0 == ":" || $0 == "." || $0.properties.isASCIIHexDigit }
    }

    // An SRV record gives the port, so the driver drops one typed after the name (MongoDBConnection.stripPort).
    static func mongoSeedListHost(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespaces)
        guard let colon = trimmed.lastIndex(of: ":") else { return trimmed }
        let port = trimmed[trimmed.index(after: colon)...]
        guard !port.isEmpty, port.allSatisfy(\.isNumber) else { return trimmed }
        return String(trimmed[..<colon])
    }

    // The driver's own rules: the host list, else the host field, read as its MongoDBHostList reads them; a DNS seed
    // list for Atlas's hosts, with the fresh TLS a seed list cannot go without; and an auth database the driver always
    // names, so the client never reads one from the seed list's DNS record instead. Text the driver hands on unread goes
    // to the core whole, which refuses a host mongosh cannot take.
    private static func applyMongo(_ connection: DatabaseConnection, relayed: Bool, to target: inout TerminalCliTarget) {
        let listed = connection.additionalFields[mongoHostList]?.nilIfEmpty
        let typed = listed ?? connection.host
        var moreHosts: [TerminalCliHost] = []
        if connection.usesMongoSrv {
            // The driver's SSLConfiguration(mode: .required) keeps none of the files a disabled mode left behind.
            if target.tls.mode == .disable {
                target.tls = TerminalCliTls(mode: .require, caFile: nil, clientCert: nil, clientKey: nil, serverName: nil)
            }
            if !relayed {
                target.host = mongoSeedListHost(typed)
            }
        } else if relayed || connection.localSocketEndpoint != nil {
            if let listed, let hosts = mongoHosts(listed, defaultPort: connection.port) {
                moreHosts = Array(hosts.dropFirst())
            }
        } else if let hosts = mongoHosts(typed, defaultPort: connection.port), let first = hosts.first {
            target.host = first.host
            target.port = first.port
            moreHosts = Array(hosts.dropFirst())
        } else {
            target.host = typed
        }
        target.mongo = TerminalCliMongo(
            authDatabase: MongoToolsConnectionString.authenticationDatabase(for: connection),
            seedList: connection.usesMongoSrv,
            replicaSet: connection.mongoReplicaSet,
            moreHosts: moreHosts,
            options: mongoOptions(connection, tls: target.tls.mode)
        )
    }

    // The connection's own fields first, then what was typed or pasted with its URI, as the driver orders them; the
    // core keeps the ones mongosh has a use for.
    private static func mongoOptions(_ connection: DatabaseConnection, tls mode: TlsModeTag) -> [TerminalCliMongoOption] {
        let chosen = [
            ("authMechanism", connection.username.isEmpty ? nil : connection.mongoAuthMechanism),
            ("readPreference", connection.mongoReadPreference),
            ("w", connection.mongoWriteConcern),
        ].compactMap { name, value in value.map { (key: name, value: $0) } }
        let typed = MongoTypedParameters.sent(
            by: connection,
            besides: chosen.map(\.key),
            tls: mode != .disable,
            skipsVerification: mode == .prefer || mode == .require
        )
        return (chosen + typed).map { TerminalCliMongoOption(name: $0.key, value: $0.value) }
    }

    // The service or SID the connection names, else its database field, as the driver picks.
    private static func oracleIdentifier(_ connection: DatabaseConnection) -> String {
        let fields = connection.additionalFields
        let chosen = fields[OracleField.connectionType] == "sid" ? fields[OracleField.sid] : fields[OracleField.serviceName]
        return chosen?.nilIfEmpty ?? connection.database
    }

    private static func oracle(_ connection: DatabaseConnection) -> TerminalCliOracle {
        let fields = connection.additionalFields
        let role: TerminalCliOracleRole = switch fields[OracleField.role] {
        case "sysdba": .sysDba
        case "sysoper": .sysOper
        default: .normal
        }
        let encryption: TerminalCliOracleEncryption = switch fields[OracleField.networkEncryption] {
        case "rejected": .rejected
        case "requested": .requested
        case "required": .required
        default: .accepted
        }
        return TerminalCliOracle(sid: fields[OracleField.connectionType] == "sid", role: role, encryption: encryption)
    }
}
