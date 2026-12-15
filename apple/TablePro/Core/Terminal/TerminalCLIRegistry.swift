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
        default:
            return nil
        }
    }

    // Sentinel and Cluster route through hosts the client cannot follow from one endpoint, so they get no client. Nor does
    // a Kerberos sign-in that requires GSS encryption: psql's plan carries no GSS setting, and in a verifying TLS mode
    // turns GSS encryption off (core ADR 0136).
    static func entry(for connection: DatabaseConnection, serverVersion: String?) -> Entry? {
        let fields = connection.additionalFields
        if connection.type == .redis, RedisConnectionMode.resolve(additionalFields: fields) != .standalone {
            return nil
        }
        let found = entry(for: connection.type, serverVersion: serverVersion)
        if found?.engine == .postgres, KerberosAuthFields.isSelected(in: fields),
           fields[KerberosAuthFields.gssEncryptionFieldId] == "require" {
            return nil
        }
        return found
    }

    // The fields the connect resolved, since a saved one may hold an environment reference.
    static func entry(for session: ConnectionSession) -> Entry? {
        entry(for: session.effectiveConnection ?? session.connection, serverVersion: session.driver?.serverVersion)
    }

    static func client(named name: String) -> Client? {
        [psql, mysql, mariadb, sqlite3, redisCli].first { $0.name == name }
    }

    // A closed set, never interpolated: System Settings binds an App Shortcut to a menu item's exact title.
    static func openTitle(for client: Client?) -> String {
        switch client?.name {
        case "psql": String(localized: "Open in psql")
        case "mysql": String(localized: "Open in mysql")
        case "mariadb": String(localized: "Open in mariadb")
        case "sqlite3": String(localized: "Open in sqlite3")
        case "redis-cli": String(localized: "Open in redis-cli")
        default: String(localized: "Open in Command-Line Client")
        }
    }

    static func exitedTitle(for client: Client?) -> String {
        switch client?.name {
        case "psql": String(localized: "psql Exited")
        case "mysql": String(localized: "mysql Exited")
        case "mariadb": String(localized: "mariadb Exited")
        case "sqlite3": String(localized: "sqlite3 Exited")
        case "redis-cli": String(localized: "redis-cli Exited")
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
        let tls = TerminalCliTls(
            mode: tlsMode(ssl.mode),
            caFile: ssl.caCertificatePath.nilIfEmpty,
            clientCert: ssl.clientCertificatePath.nilIfEmpty,
            clientKey: ssl.clientKeyPath.nilIfEmpty,
            serverName: nil
        )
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
        case .postgres, .mySql, .mariaDb: database = browsed ?? connection.database
        }
        let redisIndex = browsed.flatMap(RedisDatabaseIndex.parse) ?? connection.redisDatabaseIndex
        return TerminalCliTarget(
            engine: engine,
            host: host,
            port: UInt16(clamping: port),
            database: database,
            user: ConnectionCredentialResolver.resolveUsername(for: connection),
            tls: tls,
            redisDatabase: engine == .redis ? UInt32(exactly: redisIndex) : nil,
            relayPort: relayPort
        )
    }
}
