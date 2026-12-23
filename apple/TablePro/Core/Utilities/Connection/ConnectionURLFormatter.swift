//
//  ConnectionURLFormatter.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProRedisCore
import TableProSSHConfig

@MainActor
struct ConnectionURLFormatter {
    // The commands that copy a URL ask here first: one the parser refuses, or reads back as another database or another
    // server, is no use.
    static func canFormat(_ connection: DatabaseConnection) -> Bool {
        ConnectionURLParser.resolveDBType(from: urlScheme(for: connection.type)) == connection.type
            && !reachesItsServerAnotherWay(connection)
            && addressed(connection) != nil
    }

    static func format(
        _ record: DatabaseConnection,
        password: String?,
        sshPassword: String?,
        sshProfile: SSHProfile? = nil
    ) -> String {
        // The profile as it stands, or its password would go out with the server of a stale snapshot.
        let routed = sshProfile?.applied(to: record) ?? record
        let connection = addressed(routed) ?? routed
        let scheme = urlScheme(for: connection.type)

        if connection.type == .duckdb {
            return formatDuckDB(connection, sshPassword: sshPassword)
        }

        if ConnectionURLParser.opensDatabaseFile(connection.type) {
            return formatFile(connection.database, scheme: scheme, connection: connection)
        }

        let ssh = connection.resolvedSSHConfig
        if ssh.enabled {
            return formatSSH(
                connection, sshConfig: ssh, scheme: scheme, omittedPort: omittedPort(for: connection),
                password: password, sshPassword: sshPassword
            )
        }

        if connection.type.pluginTypeId == DatabaseType.mongodb.rawValue, connection.mongoUseSrv {
            return formatMongoSrv(connection, password: password)
        }

        return formatStandard(connection, scheme: scheme, omittedPort: omittedPort(for: connection), password: password)
    }

    // MARK: - Private

    // No URL can say these, so one would lead somewhere else: a file or a socket on an SSH server, jump hosts, a tunnel
    // that names the server itself, and the node lists of Redis Sentinel and Cluster.
    private static func reachesItsServerAnotherWay(_ connection: DatabaseConnection) -> Bool {
        let ssh = connection.resolvedSSHConfig
        return ssh.forwardsRemoteFile
            || (ssh.enabled && (connection.sshForwardUnixSocketPath != nil || !ssh.jumpHosts.isEmpty))
            || connection.enabledTunnelKinds.contains { [.cloudflare, .cloudSQLProxy, .tunnelCommand].contains($0) }
            || (connection.type == .redis
                && RedisConnectionMode.resolve(additionalFields: connection.additionalFields) != .standalone)
    }

    // libSQL and Cloudflare D1 keep their server in a field of their own and leave Host at its default. Importing a URL
    // fills the same fields with an HTTPS address and no path, so a libSQL file or any other address has no URL.
    private static func addressed(_ connection: DatabaseConnection) -> DatabaseConnection? {
        var addressed = connection
        switch connection.type.pluginTypeId {
        case "libSQL":
            let field = connection.additionalFields["databaseUrl"]?.trimmingCharacters(in: .whitespaces) ?? ""
            guard connection.additionalFields["libsqlMode"] != "local",
                  let url = URLComponents(string: field), ["https", "libsql"].contains(url.scheme?.lowercased()),
                  ["", "/"].contains(url.path), let host = url.host, !host.isEmpty else { return nil }
            addressed.host = host
            addressed.port = url.port ?? connection.type.defaultPort
        case "Cloudflare D1":
            let account = connection.additionalFields["cfAccountId"]?.trimmingCharacters(in: .whitespaces) ?? ""
            guard !account.isEmpty else { return nil }
            addressed.host = account
            addressed.port = connection.type.defaultPort
        default:
            break
        }
        return addressed
    }

    // The port the parser fills in for a URL that names none. A TLS URL can get another one, as ClickHouse's 8443, and
    // then the default port has to be written.
    private static func omittedPort(for connection: DatabaseConnection) -> Int? {
        let port = connection.type.defaultPort
        return connection.type.portWhenOmitted(tlsEnabled: connection.sslConfig.isEnabled) == port ? port : nil
    }

    // A server such as Redis can take a password with no username: `redis://:password@host`.
    private static func login(username: String, password: String?) -> String {
        let secret = password.flatMap { $0.isEmpty ? nil : ":\(percentEncodeUserinfo($0))" } ?? ""
        guard !username.isEmpty || !secret.isEmpty else { return "" }
        return "\(percentEncodeUserinfo(username))\(secret)@"
    }

    private static func urlScheme(for type: DatabaseType) -> String {
        PluginMetadataRegistry.shared.snapshot(for: type)?.primaryUrlScheme
            ?? type.rawValue.lowercased()
    }

    // Encoded, a `?`, `#` or `%` in a file name stays in the path the parser reads back.
    private static func formatFile(_ path: String, scheme: String, connection: DatabaseConnection) -> String {
        let url = "\(scheme)://\(path.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? path)"
        let params = [nameParameter(connection), colorParameter(connection), envParameter(connection)].compactMap { $0 }
        return params.isEmpty ? url : "\(url)?\(params.joined(separator: "&"))"
    }

    private static func formatDuckDB(_ connection: DatabaseConnection, sshPassword: String?) -> String {
        let mode = connection.additionalFields["duckdbMode"]
        if mode == "remote" {
            return formatDuckDBRemote(connection, sshPassword: sshPassword)
        }
        // MotherDuck's own connection string, which other DuckDB clients open as is. The token never goes in it.
        if mode == "motherduck" {
            let database = (connection.additionalFields["duckdbMotherDuckDatabase"] ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            return "md:\(database)"
        }
        let database = connection.additionalFields["duckdbFilePath"].flatMap { $0.isEmpty ? nil : $0 }
            ?? connection.database
        return formatFile(database, scheme: "duckdb", connection: connection)
    }

    private static func formatDuckDBRemote(_ connection: DatabaseConnection, sshPassword: String?) -> String {
        let host = connection.additionalFields["duckdbHost"] ?? ""
        let port = connection.additionalFields["duckdbPort"].flatMap { Int($0.trimmingCharacters(in: .whitespaces)) }
        let alias = connection.additionalFields["duckdbAlias"] ?? ""

        // The SSH shape names the server in Host and Port, so the row's own fields stand in for the placeholder there.
        let ssh = connection.resolvedSSHConfig
        if ssh.enabled {
            var server = connection
            server.host = host
            server.port = port ?? connection.type.defaultPort
            server.database = alias
            server.username = ""
            return formatSSH(
                server, sshConfig: ssh, scheme: "quack", omittedPort: connection.type.defaultPort,
                password: nil, sshPassword: sshPassword
            )
        }

        var url = "quack://\(HostListEndpoint.urlHost(host))"
        if let port {
            url += ":\(port)"
        }
        if !alias.isEmpty {
            // Encoded as the other formats' database is: a raw `#` or `?` would end the path and drop the
            // TLS parameters after it, and the copy would reopen as Automatic.
            url += "/\(alias.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? alias)"
        }
        var params: [String] = []
        if let sslParam = sslModeParam(for: connection) {
            params.append("sslmode=\(sslParam)")
        }
        if let fingerprintParam = DuckDBSSLModeField.fingerprintParam(for: connection.additionalFields) {
            params.append(fingerprintParam)
        }
        if !params.isEmpty {
            url += "?" + params.joined(separator: "&")
        }
        return url
    }

    // An SRV record names the servers and their ports, so the URL carries the lookup name alone.
    private static func formatMongoSrv(_ connection: DatabaseConnection, password: String?) -> String {
        var result = "mongodb+srv://"
        result += login(username: connection.username, password: password)
        let listed = connection.additionalFields["mongoHosts"]?
            .split(separator: ",").first.map { $0.trimmingCharacters(in: .whitespaces) }
        let host = listed.flatMap { $0.isEmpty ? nil : $0 } ?? connection.host
        result += host.split(separator: ":").first.map(String.init) ?? host
        let database = connection.database
        result += "/\(database.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? database)"
        let query = buildQueryString(connection)
        return query.isEmpty ? result : "\(result)?\(query)"
    }

    private static func formatSSH(
        _ connection: DatabaseConnection,
        sshConfig ssh: SSHConfiguration,
        scheme: String,
        omittedPort: Int?,
        password: String?,
        sshPassword: String?
    ) -> String {
        var result = "\(scheme)+ssh://"

        result += login(username: ssh.username, password: sshPassword)
        result += HostListEndpoint.urlHost(ssh.host)
        if let port = ssh.port, port != 22 {
            result += ":\(port)"
        }

        result += "/"

        result += login(username: connection.username, password: password)

        result += HostListEndpoint.urlHost(connection.host)
        if connection.port != omittedPort {
            result += ":\(connection.port)"
        }

        var sshPathComponent = connection.type == .oracle
            ? (connection.oracleServiceName ?? connection.database)
            : connection.database
        if connection.type == .redis {
            sshPathComponent = redisPath(for: connection)
        }
        sshPathComponent += catalogSchemaSuffix(for: connection, path: sshPathComponent)
        // As the direct form encodes its path. A raw `?` or `#` here ended the path and dropped every
        // parameter after it, TLS included, and the parser takes the last `@` as the end of the login.
        result += "/\(sshPathComponent.addingPercentEncoding(withAllowedCharacters: sshPathAllowed) ?? sshPathComponent)"

        let query = buildQueryString(connection, sshConfig: ssh)
        if !query.isEmpty {
            result += "?\(query)"
        }

        return result
    }

    private static func formatStandard(
        _ connection: DatabaseConnection,
        scheme: String,
        omittedPort: Int?,
        password: String?
    ) -> String {
        var result = "\(scheme)://"

        result += login(username: connection.username, password: password)

        let socket = connection.localSocketEndpoint
        let socketIsDirectory = connection.type.localSocketIsDirectory
        if let socket {
            result += "localhost"
            if socketIsDirectory, socket.port != omittedPort {
                result += ":\(socket.port)"
            }
        } else if connection.type.pluginTypeId == "MongoDB",
           let mongoHosts = connection.additionalFields["mongoHosts"], !mongoHosts.isEmpty {
            result += mongoHosts
        } else {
            result += HostListEndpoint.urlHost(connection.host)
            if connection.port != omittedPort {
                result += ":\(connection.port)"
            }
        }

        var pathComponent = connection.type == .oracle
            ? (connection.oracleServiceName ?? connection.database)
            : connection.database
        if connection.type == .redis {
            pathComponent = redisPath(for: connection)
        }
        pathComponent += catalogSchemaSuffix(for: connection, path: pathComponent)
        // Unencoded, a `#` or `?` in the name would swallow the query, socket included.
        result += "/\(pathComponent.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? pathComponent)"

        var params: [String] = []
        if let socket {
            params.append(
                socketIsDirectory
                    ? "host=\(percentEncodeSocketDirectory(socket.path))"
                    : "socket=\(percentEncodeSocketPath(socket.path))"
            )
        }
        let query = buildQueryString(connection)
        if !query.isEmpty {
            params.append(query)
        }
        if !params.isEmpty {
            result += "?\(params.joined(separator: "&"))"
        }

        return result
    }

    private static let unreservedAllowed = CharacterSet(
        charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~"
    )

    // MySQL's documented form, `socket=%2Ftmp%2Fmysql.sock`. Only unreserved characters stay
    // literal, so `+` and a space survive both percent and form decoding.
    private static func percentEncodeSocketPath(_ path: String) -> String {
        path.addingPercentEncoding(withAllowedCharacters: unreservedAllowed) ?? path
    }

    // libpq's documented form, `?host=/var/run/postgresql`: a query keeps `/` as it is.
    private static func percentEncodeSocketDirectory(_ path: String) -> String {
        path.addingPercentEncoding(withAllowedCharacters: unreservedAllowed.union(CharacterSet(charactersIn: "/"))) ?? path
    }

    // Trino and Presto read the path as /catalog/schema, as ConnectionURLParser does.
    private static let sshPathAllowed = CharacterSet.urlPathAllowed.subtracting(CharacterSet(charactersIn: "@"))

    private static func catalogSchemaSuffix(for connection: DatabaseConnection, path: String) -> String {
        guard connection.type.pluginTypeId == DatabaseType.trino.rawValue, !path.isEmpty,
              let schema = connection.additionalFields["trinoSchema"]?.trimmingCharacters(in: .whitespaces),
              !schema.isEmpty else { return "" }
        return "/\(schema)"
    }

    private static func redisPath(for connection: DatabaseConnection) -> String {
        let index = connection.redisDatabaseIndex
        return index == 0 ? "" : String(index)
    }

    private static func buildQueryString(
        _ connection: DatabaseConnection,
        sshConfig: SSHConfiguration? = nil
    ) -> String {
        let ssh = sshConfig ?? connection.sshConfig
        var params: [String] = []

        if let name = nameParameter(connection) {
            params.append(name)
        }

        if ssh.enabled && ssh.authMethod == .privateKey {
            params.append("usePrivateKey=true")
        }

        if ssh.enabled && ssh.authMethod == .sshAgent {
            params.append("useSSHAgent=true")
            if !ssh.agentSocketPath.isEmpty {
                let encoded = ssh.agentSocketPath
                    .addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ssh.agentSocketPath
                params.append("agentSocket=\(encoded)")
            }
        }

        if ssh.enabled && ssh.authMethod == .none {
            params.append("sshNoAuth=true")
        }

        if let sslParam = sslModeParam(for: connection) {
            params.append("sslmode=\(sslParam)")
        }

        if connection.type == .duckdb,
           let fingerprintParam = DuckDBSSLModeField.fingerprintParam(for: connection.additionalFields) {
            params.append(fingerprintParam)
        }

        if let color = colorParameter(connection) {
            params.append(color)
        }

        if let env = envParameter(connection) {
            params.append(env)
        }

        params.append(contentsOf: mongoParameters(connection))

        return params.joined(separator: "&")
    }

    private static func nameParameter(_ connection: DatabaseConnection) -> String? {
        connection.name.isEmpty ? nil : "name=\(formEncode(connection.name))"
    }

    private static func colorParameter(_ connection: DatabaseConnection) -> String? {
        colorHex(connection.color).map { "statusColor=\($0)" }
    }

    // The stored name, which ConnectionURLParser.environment(named:) reads back in any language.
    private static func envParameter(_ connection: DatabaseConnection) -> String? {
        let environment = ConnectionEnvironment.stored(in: connection.additionalFields)
        guard environment != .none else { return nil }
        return "env=\(environment.rawValue)"
    }

    // The standard option names, so the URL opens in other MongoDB tools as well as here: the fields, then the typed
    // parameters the driver sends beside them.
    private static func mongoParameters(_ connection: DatabaseConnection) -> [String] {
        let fields: [(key: String, value: String?)] = [
            ("authSource", connection.mongoAuthSource),
            ("authMechanism", connection.mongoAuthMechanism),
            ("replicaSet", connection.mongoReplicaSet),
            ("readPreference", connection.mongoReadPreference),
            ("w", connection.mongoWriteConcern),
            ("uuidRepresentation", connection.additionalFields["mongoUuidRepresentation"].flatMap { $0.isEmpty ? nil : $0 })
        ]
        let written = fields.compactMap { key, value in value.map { (key: key, value: $0) } }
        // An SRV connection always runs TLS, without verification while the SSL mode is still Disabled.
        let ssl = connection.usesMongoSrv && !connection.sslConfig.isEnabled
            ? SSLConfiguration(mode: .required) : connection.sslConfig
        let typed = MongoTypedParameters.sent(
            by: connection, besides: written.map(\.key),
            tls: ssl.isEnabled, skipsVerification: ssl.mode == .preferred || ssl.mode == .required
        )
        return (written + typed).map { "\(percentEncodeMongoOption($0.key))=\(percentEncodeMongoOption($0.value))" }
    }

    // The parser reads `name` and `env` form-style, a space as `+`, so a literal `+` is written `%2B`.
    private static func formEncode(_ value: String) -> String {
        let allowed = unreservedAllowed.union(CharacterSet(charactersIn: " "))
        return (value.addingPercentEncoding(withAllowedCharacters: allowed) ?? value).replacingOccurrences(of: " ", with: "+")
    }

    // Other MongoDB drivers split options on `;` and read `+` as a space, so only unreserved characters stay literal.
    private static func percentEncodeMongoOption(_ value: String) -> String {
        value.addingPercentEncoding(withAllowedCharacters: unreservedAllowed) ?? value
    }

    private static func colorHex(_ color: ConnectionColor) -> String? {
        switch color {
        case .none: return nil
        case .red: return "FF3B30"
        case .orange: return "FF9500"
        case .yellow: return "FFCC00"
        case .green: return "34C759"
        case .blue: return "007AFF"
        case .purple: return "AF52DE"
        case .pink: return "FF2D55"
        case .gray: return "8E8E93"
        }
    }

    private static func sslModeParam(for connection: DatabaseConnection) -> String? {
        guard connection.type != .etcd else {
            return EtcdTLSModeField.sslMode(forFieldValue: connection.additionalFields[EtcdTLSModeField.fieldId])
                .map(sslModeParamValue)
        }
        guard connection.type != .duckdb else {
            return DuckDBSSLModeField.sslMode(forFieldValue: connection.additionalFields[DuckDBSSLModeField.fieldId])
                .map(sslModeParamValue)
        }
        guard !connection.localSocketSkipsTLS else { return nil }
        let mode = connection.sslConfig.mode
        let portImpliesTLS = connection.type.impliedSSLMode(forPort: connection.port) != nil
        guard mode != connection.type.defaultSSLMode || portImpliesTLS else { return nil }
        return sslModeParamValue(mode)
    }

    private static func sslModeParamValue(_ mode: SSLMode) -> String {
        switch mode {
        case .disabled: return "disable"
        case .preferred: return "prefer"
        case .required: return "require"
        case .verifyCa: return "verify-ca"
        case .verifyIdentity: return "verify-full"
        }
    }

    private static func percentEncodeUserinfo(_ value: String) -> String {
        var allowed = CharacterSet.urlUserAllowed
        allowed.remove(charactersIn: ":@")
        return value.addingPercentEncoding(withAllowedCharacters: allowed) ?? value
    }
}
