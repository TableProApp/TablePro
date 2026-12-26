//
//  ConnectionURLParser.swift
//  TablePro
//

import Foundation
import TableProCoreTypes
import TableProPluginKit
import TableProRedisCore

struct ParsedConnectionURL {
    let type: DatabaseType
    let host: String
    let port: Int?
    let database: String
    let username: String
    let password: String
    let sslMode: SSLMode?
    let disablesTLS: Bool
    let authSource: String?
    let sshHost: String?
    let sshPort: Int?
    let sshUsername: String?
    let sshPassword: String?
    let usePrivateKey: Bool?
    let useSSHAgent: Bool?
    let sshNoAuth: Bool?
    let agentSocket: String?
    let connectionName: String?
    let redisDatabase: Int?
    let statusColor: String?
    let envTag: String?
    let schema: String?
    let tableName: String?
    let isView: Bool
    let filterColumn: String?
    let filterOperation: String?
    let filterValue: String?
    let filterCondition: String?
    let oracleServiceName: String?
    let safeModeLevel: Int?
    let useSrv: Bool
    let mongoQueryParams: [String: String]
    let multiHost: String?
    let additionalFields: [String: String]

    var environment: ConnectionEnvironment? {
        envTag.flatMap(ConnectionURLParser.environment(named:))
    }

    var localSocketPath: String? {
        MySQLLocalSocket.path(in: additionalFields)
    }

    var localSocketFile: String? {
        localSocketPath.map { LocalSocketEndpoint(path: $0, port: resolvedPort, type: type).socketFile }
    }

    var suggestedName: String {
        if let connectionName, !connectionName.isEmpty {
            return connectionName
        }
        let typeName = type.rawValue
        if namesDatabaseFile {
            // Named the way opening the file itself names it.
            let stem = ((database as NSString).lastPathComponent as NSString).deletingPathExtension
            return stem.isEmpty ? typeName : stem
        }
        let displayHost = multiHost?.split(separator: ",").first.map(String.init) ?? host
        let displayDatabase = database.isEmpty ? (oracleServiceName ?? "") : database
        if !displayDatabase.isEmpty {
            return "\(typeName) \(displayHost)/\(displayDatabase)"
        }
        if !displayHost.isEmpty {
            return "\(typeName) \(displayHost)"
        }
        return typeName
    }

    // A quack:// URL always has a host; a duckdb:// file URL never does, nor does an md: MotherDuck string.
    var namesDatabaseFile: Bool {
        host.isEmpty && ConnectionURLParser.opensDatabaseFile(type) && additionalFields["duckdbMode"] != "motherduck"
    }
}

enum ConnectionURLParseError: Error, LocalizedError, Equatable {
    case emptyString
    case invalidURL
    case unsupportedScheme(String)
    case missingHost
    case invalidRedisDatabaseIndex(String)
    case invalidSocketPath(MySQLLocalSocket.PathIssue)
    case invalidPostgreSQLSocketPath(PostgreSQLLocalSocket.PathIssue)

    var errorDescription: String? {
        switch self {
        case .emptyString:
            return String(localized: "Connection URL cannot be empty")
        case .invalidURL:
            return String(localized: "Invalid connection URL format")
        case .unsupportedScheme(let scheme):
            return String(format: String(localized: "Unsupported database scheme: %@"), scheme)
        case .missingHost:
            return String(localized: "Connection URL must include a host")
        case .invalidRedisDatabaseIndex(let path):
            return String(format: String(localized: "%@ is not a Redis database index."), path)
        case .invalidSocketPath(let issue):
            return issue.message
        case .invalidPostgreSQLSocketPath(let issue):
            return issue.message
        }
    }
}

struct ConnectionURLParser {
    private static let jdbcPrefix = "jdbc:"

    static func parse(_ urlString: String) -> Result<ParsedConnectionURL, ConnectionURLParseError> {
        let trimmed = urlString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return .failure(.emptyString)
        }

        if let motherDuck = parseMotherDuck(trimmed) { return motherDuck }
        guard let schemeEnd = trimmed.range(of: "://") else {
            return .failure(.invalidURL)
        }

        var scheme = trimmed[trimmed.startIndex..<schemeEnd.lowerBound].lowercased()
        let isSSH = scheme.hasSuffix("+ssh")
        if isSSH {
            scheme = String(scheme.dropLast(4))
        }
        let transportSuffix = scheme.lastIndex(of: "+").map { String(scheme[$0...]) }
        if let transportSuffix, transportSuffix != "+srv" {
            scheme = String(scheme.dropLast(transportSuffix.count))
        }
        scheme = schemeWithoutJDBCPrefix(scheme)

        guard let dbType = resolveDBType(from: scheme) else {
            return .failure(.unsupportedScheme(scheme))
        }

        let isSrv = scheme == "mongodb+srv"
        let schemeMode = schemeSSLMode(scheme, transportSuffix: transportSuffix)

        if opensDatabaseFile(dbType), dbType != .duckdb || scheme == "duckdb" {
            return parseFileURL(String(trimmed[schemeEnd.upperBound...]), type: dbType)
        }

        if isSSH {
            // Such a driver dials the address itself, so the SSH server the link names would never be used.
            guard !dbType.keepsServerInOwnField else { return .failure(.unsupportedScheme("\(scheme)+ssh")) }
            return parseSSHURL(trimmed, schemeEnd: schemeEnd, dbType: dbType, schemeMode: schemeMode, isSrv: isSrv)
        }

        // Multi-host MongoDB URI: URLComponents can't parse comma-separated hosts
        if dbType == .mongodb && !isSrv {
            let afterScheme = String(trimmed[schemeEnd.upperBound...])
            if let multiHostResult = parseMultiHostMongoDB(afterScheme, dbType: dbType, schemeMode: schemeMode) {
                return .success(multiHostResult)
            }
        }

        var afterScheme = String(trimmed[schemeEnd.upperBound...])
        if dbType == .mssql {
            afterScheme = escapingInstanceSeparator(in: afterScheme)
        }
        let httpURL = "http://" + afterScheme
        guard let components = URLComponents(string: httpURL) else {
            return .failure(.invalidURL)
        }

        let endpoint: Endpoint
        switch resolveEndpoint(components, type: dbType) {
        case .success(let resolved): endpoint = resolved
        case .failure(let error): return .failure(error)
        }

        let ext = parseQueryItems(components.percentEncodedQueryItems, dbType: dbType)

        let rawPort = endpoint.port ?? components.port
        let sslMode = ext.resolvedSSLMode(for: dbType, port: rawPort ?? dbType.defaultPort, schemeMode: schemeMode)
        let port = significantPort(rawPort, for: dbType, sslMode: sslMode)
        let username = components.percentEncodedUser.flatMap {
            $0.removingPercentEncoding
        } ?? ext.user ?? ""
        let password = components.percentEncodedPassword.flatMap {
            $0.removingPercentEncoding
        } ?? ext.password ?? ""

        let catalogPath = databasePath(components.path, type: dbType)
        var database = catalogPath.database
        guard let serverFields = dbType.serverFields(host: endpoint.host, port: port) else {
            return .failure(.invalidURL)
        }
        // Redis-specific: parse database index from path
        var redisDatabase: Int?
        if dbType == .redis {
            switch redisDatabaseIndex(fromPath: database) {
            case .success(let index):
                redisDatabase = index
                database = ""
            case .failure(let error):
                return .failure(error)
            }
        }

        // Oracle-specific: path component is the service name, not the database name
        var oracleServiceName: String?
        if dbType == .oracle && !database.isEmpty {
            oracleServiceName = database
            database = ""
        }

        // An SRV record names the ports itself.
        let effectivePort = isSrv ? nil : port
        let tls = ImportedTLS(sslMode: sslMode, disablesTLS: ext.disablesTLS, sslFingerprint: ext.sslFingerprint, type: dbType)

        return .success(ParsedConnectionURL(
            type: dbType,
            host: endpoint.host,
            port: effectivePort,
            database: database,
            username: username,
            password: password,
            sslMode: tls.sslMode,
            disablesTLS: tls.disablesTLS,
            authSource: ext.authSource,
            sshHost: nil,
            sshPort: nil,
            sshUsername: nil,
            sshPassword: nil,
            usePrivateKey: nil,
            useSSHAgent: nil,
            sshNoAuth: nil,
            agentSocket: nil,
            connectionName: ext.connectionName,
            redisDatabase: redisDatabase,
            statusColor: ext.statusColor,
            envTag: ext.envTag,
            schema: ext.schema,
            tableName: ext.tableName,
            isView: ext.isView,
            filterColumn: ext.filterColumn,
            filterOperation: ext.filterOperation,
            filterValue: ext.filterValue,
            filterCondition: ext.filterCondition,
            oracleServiceName: oracleServiceName,
            safeModeLevel: ext.safeModeLevel,
            useSrv: isSrv,
            mongoQueryParams: ext.mongoQueryParams,
            multiHost: nil,
            additionalFields: tls.additionalFields.merging(endpoint.socketFields) { _, socket in socket }
                .merging(catalogPath.fields) { current, _ in current }
                .merging(quackFields(type: dbType, host: endpoint.host, port: rawPort, alias: database)) { current, _ in current }
                .merging(serverFields) { current, _ in current }
        ))
    }

    static func opensDatabaseFile(_ type: DatabaseType) -> Bool {
        type == .sqlite || type == .duckdb
            || PluginMetadataRegistry.shared.snapshot(for: type)?.connectionMode == .fileBased
    }

    // The path ends at the first `?` as on any other scheme, so a file name's own `?` arrives as `%3F`.
    private static func parseFileURL(
        _ afterScheme: String,
        type: DatabaseType
    ) -> Result<ParsedConnectionURL, ConnectionURLParseError> {
        let queryStart = afterScheme.firstIndex(of: "?")
        let encodedPath = queryStart.map { String(afterScheme[..<$0]) } ?? afterScheme
        let path = encodedPath.removingPercentEncoding ?? encodedPath
        // The drivers open a C string, so a decoded NUL would open the path before it, not the one the alert shows.
        // SQLite reads a `file:` name as a URI of its own and decodes it again, which reaches the same truncation.
        guard !path.utf8.contains(0), !path.lowercased().hasPrefix("file:") else { return .failure(.invalidURL) }
        let ext = parseQueryItems(
            queryStart.map { queryItems(String(afterScheme[afterScheme.index(after: $0)...])) },
            dbType: type
        )
        return .success(ParsedConnectionURL(
            type: type,
            host: "",
            port: nil,
            database: path,
            username: "",
            password: "",
            sslMode: nil,
            disablesTLS: false,
            authSource: nil,
            sshHost: nil,
            sshPort: nil,
            sshUsername: nil,
            sshPassword: nil,
            usePrivateKey: nil,
            useSSHAgent: nil,
            sshNoAuth: nil,
            agentSocket: nil,
            connectionName: ext.connectionName,
            redisDatabase: nil,
            statusColor: ext.statusColor,
            envTag: ext.envTag,
            schema: ext.schema,
            tableName: ext.tableName,
            isView: ext.isView,
            filterColumn: ext.filterColumn,
            filterOperation: ext.filterOperation,
            filterValue: ext.filterValue,
            filterCondition: ext.filterCondition,
            oracleServiceName: nil,
            safeModeLevel: ext.safeModeLevel,
            useSrv: false,
            mongoQueryParams: [:],
            multiHost: nil,
            additionalFields: [:]
        ))
    }

    // Trino and Presto read the path as /catalog/schema, as their JDBC drivers do. An SSH URL's
    // path arrives still percent-encoded, so its two names are decoded after the split.
    private static func databasePath(
        _ rawPath: String,
        type: DatabaseType,
        percentEncoded: Bool = false
    ) -> (database: String, fields: [String: String]) {
        let path = rawPath.hasPrefix("/") ? String(rawPath.dropFirst()) : rawPath
        let decode: (String) -> String = { percentEncoded ? ($0.removingPercentEncoding ?? $0) : $0 }
        guard type.pluginTypeId == DatabaseType.trino.rawValue, let slash = path.firstIndex(of: "/") else {
            return (decode(path), [:])
        }
        let schema = decode(String(path[path.index(after: slash)...]))
        return (decode(String(path[..<slash])), schema.isEmpty ? [:] : ["trinoSchema": schema])
    }

    // Only quack:// reaches here for DuckDB. Its driver reads the server from these fields and never the built-in host
    // or database, so a link opens the same server the form would; an alias left out is the one the form starts with.
    // The port as the URL wrote it, the default included: a link that names 9494 must not match a row on 9500.
    private static func quackFields(type: DatabaseType, host: String, port: Int?, alias: String) -> [String: String] {
        guard type == .duckdb else { return [:] }
        var fields = ["duckdbMode": "remote", "duckdbHost": host]
        if let port {
            fields["duckdbPort"] = String(port)
        }
        let defaultAlias = PluginMetadataRegistry.shared.snapshot(for: type)?.connection.additionalConnectionFields
            .first { $0.id == "duckdbAlias" }?.defaultValue ?? ""
        let resolvedAlias = alias.isEmpty ? defaultAlias : alias
        if !resolvedAlias.isEmpty {
            fields["duckdbAlias"] = resolvedAlias
        }
        return fields
    }

    private typealias Endpoint = (host: String, socketFields: [String: String], port: Int?)

    private static func resolveEndpoint(
        _ components: URLComponents,
        type: DatabaseType
    ) -> Result<Endpoint, ConnectionURLParseError> {
        if type.localSocketIsDirectory {
            return libpqEndpoint(in: components, type: type)
        }
        return localSocketPath(in: components, type: type).flatMap { socketPath in
            if let socketPath {
                return .success(("localhost", [MySQLLocalSocket.fieldKey: socketPath], nil))
            }
            guard let host = components.host, !host.isEmpty else {
                return .failure(.missingHost)
            }
            guard !holdsJDBCProperties(host, type: type) else { return .failure(.invalidURL) }
            return .success((instanceHost(bareHost(host), port: components.port, type: type), [:], nil))
        }
    }

    // `HOST\NAME` is how SQL Server names an instance, and URLComponents refuses the bare backslash.
    private static func escapingInstanceSeparator(in afterScheme: String) -> String {
        let end = afterScheme.firstIndex { "/?#".contains($0) } ?? afterScheme.endIndex
        let start = afterScheme[..<end].lastIndex(of: "@") ?? afterScheme.startIndex
        guard let separator = afterScheme[start..<end].firstIndex(of: "\\") else { return afterScheme }
        return afterScheme.replacingCharacters(in: separator...separator, with: "%5C")
    }

    // A written port goes straight to the instance, 1433 too, so its name says nothing more.
    private static func instanceHost(_ host: String, port: Int?, type: DatabaseType) -> String {
        guard type == .mssql, port != nil else { return host }
        return ServerInstanceName(host).host
    }

    // `;databaseName=...` after a SQL Server's host, which URLComponents reads as part of it.
    private static func holdsJDBCProperties(_ host: String, type: DatabaseType) -> Bool {
        type == .mssql && host.contains(";")
    }

    // URLComponents keeps an IPv6 literal's brackets, which are URL syntax: a driver dials the bare address,
    // as the SSH form already reads it.
    static func bareHost(_ host: String) -> String {
        guard host.hasPrefix("["), host.hasSuffix("]"), host.count > 2 else { return host }
        return String(host.dropFirst().dropLast())
    }

    // libpq's rules: query `host` and `port` win, and a host starting with `/` is the socket directory.
    private static func libpqEndpoint(
        in components: URLComponents,
        type: DatabaseType
    ) -> Result<Endpoint, ConnectionURLParseError> {
        let items = components.percentEncodedQueryItems ?? []
        // nil when absent; an empty value is present and means libpq's default.
        func queryValue(_ name: String) -> String?? {
            guard let item = items.last(where: { $0.name.lowercased() == name }) else { return nil }
            return .some((item.value ?? "").removingPercentEncoding?.trimmingCharacters(in: .whitespaces))
        }
        let port: Int?
        switch queryValue("port") {
        case .none:
            port = components.port
        case .some(.none):
            return .failure(.invalidURL)
        case .some(.some(let raw)):
            guard !raw.isEmpty else {
                port = nil
                break
            }
            guard let value = Int(raw), (1...65_535).contains(value) else { return .failure(.invalidURL) }
            port = value
        }
        let host: String
        switch queryValue("host") {
        case .none:
            host = components.host.map(bareHost) ?? ""
        case .some(.none):
            return .failure(.invalidURL)
        case .some(.some(let raw)):
            host = raw
        }
        guard host.hasPrefix("/") else {
            guard !host.isEmpty else { return .failure(.missingHost) }
            return .success((host, [:], port ?? type.defaultPort))
        }
        let socket = PostgreSQLLocalSocket.endpoint(path: host, port: port ?? type.defaultPort)
        if let issue = PostgreSQLLocalSocket.issue(for: socket) {
            return .failure(.invalidPostgreSQLSocketPath(issue))
        }
        return .success(("localhost", [MySQLLocalSocket.fieldKey: socket.directory], socket.port))
    }

    private static let socketParameterNames = ["socket", "unix_socket"]

    // The mysql client's rule: only `localhost` or no host uses the socket. A bad path fails the URL,
    // since falling back to TCP on localhost can reach a different server with the same credentials.
    private static func localSocketPath(
        in components: URLComponents,
        type: DatabaseType
    ) -> Result<String?, ConnectionURLParseError> {
        let host = components.host ?? ""
        guard type.supportsLocalSocket, host.isEmpty || host.lowercased() == "localhost" else {
            return .success(nil)
        }
        let items = components.percentEncodedQueryItems ?? []
        let raw = socketParameterNames.lazy.compactMap { name in
            items.first { $0.name.lowercased() == name && !($0.value ?? "").isEmpty }?.value
        }.first
        guard let raw else { return .success(nil) }
        // Form-decoded, as URLSearchParams writes a space as `+`. MySQL's URI syntax may wrap the path in ().
        guard var path = raw.replacingOccurrences(of: "+", with: " ").removingPercentEncoding else {
            return .failure(.invalidURL)
        }
        path = path.trimmingCharacters(in: .whitespacesAndNewlines)
        if path.count >= 2, path.hasPrefix("("), path.hasSuffix(")") {
            path = String(path.dropFirst().dropLast())
        }
        guard !path.isEmpty else { return .success(nil) }
        if let issue = MySQLLocalSocket.issue(for: path) {
            return .failure(.invalidSocketPath(issue))
        }
        return .success(path)
    }

    // The TLS a scheme asks for by its name, which the query can turn off or set a stricter or looser check for. `+s` and `+ssc` are the
    // Bolt convention, as in `neo4j+s://`: the first verifies the certificate, the second accepts a self-signed one.
    private static func schemeSSLMode(_ scheme: String, transportSuffix: String?) -> SSLMode? {
        switch transportSuffix {
        case "+s": return .verifyIdentity
        case "+ssc": return .required
        default: break
        }
        switch scheme {
        case "rediss", "etcds", "mongodb+srv": return .required
        default: return nil
        }
    }

    static func resolveDBType(from scheme: String) -> DatabaseType? {
        switch scheme {
        case "postgresql", "postgres":
            return .postgresql
        case "redshift":
            return .redshift
        case "cockroachdb", "cockroach":
            return .cockroachdb
        case "mysql":
            return .mysql
        case "mariadb":
            return .mariadb
        case "sqlite":
            return .sqlite
        case "mongodb", "mongodb+srv":
            return .mongodb
        case "redis", "rediss":
            return .redis
        case "sqlserver", "mssql", "jdbc:sqlserver":
            return .mssql
        case "oracle", "jdbc:oracle:thin":
            return .oracle
        case "clickhouse", "ch":
            return .clickhouse
        case "cassandra", "cql":
            return .cassandra
        case "scylladb", "scylla":
            return .scylladb
        case "quack":
            return .duckdb
        default:
            return PluginMetadataRegistry.shared.databaseType(forUrlScheme: scheme)
        }
    }

    // SSH URL format: scheme+ssh://ssh_user@ssh_host:ssh_port/db_user:db_pass@db_host:db_port/db_name?params
    // URLComponents can't handle two user@host segments, so we parse manually.
    private static func parseSSHURL(
        _ urlString: String,
        schemeEnd: Range<String.Index>,
        dbType: DatabaseType,
        schemeMode: SSLMode?,
        isSrv: Bool
    ) -> Result<ParsedConnectionURL, ConnectionURLParseError> {
        let afterScheme = String(urlString[schemeEnd.upperBound...])

        var mainPart = afterScheme
        var queryString: String?
        if let questionIndex = afterScheme.firstIndex(of: "?") {
            mainPart = String(afterScheme[afterScheme.startIndex..<questionIndex])
            queryString = String(afterScheme[afterScheme.index(after: questionIndex)...])
        }

        guard let firstSlash = mainPart.firstIndex(of: "/") else {
            return .failure(.invalidURL)
        }

        let sshPart = String(mainPart[mainPart.startIndex..<firstSlash])
        let dbPart = String(mainPart[mainPart.index(after: firstSlash)...])

        var sshUsername: String?
        var sshPassword: String?
        var sshHostPort: String
        if let atIndex = sshPart.firstIndex(of: "@") {
            let userinfo = String(sshPart[sshPart.startIndex..<atIndex])
            if let colonIndex = userinfo.firstIndex(of: ":") {
                sshUsername = String(userinfo[userinfo.startIndex..<colonIndex])
                    .removingPercentEncoding
                let rawPass = String(userinfo[userinfo.index(after: colonIndex)...])
                    .removingPercentEncoding ?? ""
                sshPassword = rawPass.isEmpty ? nil : rawPass
            } else {
                sshUsername = userinfo.removingPercentEncoding
            }
            sshHostPort = String(sshPart[sshPart.index(after: atIndex)...])
        } else {
            sshHostPort = sshPart
        }

        guard !sshHostPort.isEmpty else {
            return .failure(.missingHost)
        }

        var sshHost: String
        var sshPort: Int?
        if let (h, p) = parseHostPort(sshHostPort) {
            sshHost = h
            sshPort = p
        } else {
            sshHost = sshHostPort
        }

        var dbUsername = ""
        var dbPassword = ""
        var dbHostPort = ""
        var database = ""

        if let atIndex = dbPart.lastIndex(of: "@") {
            let credentials = String(dbPart[dbPart.startIndex..<atIndex])
            let afterAt = String(dbPart[dbPart.index(after: atIndex)...])

            if let colonIndex = credentials.firstIndex(of: ":") {
                dbUsername = String(credentials[credentials.startIndex..<colonIndex])
                    .removingPercentEncoding ?? ""
                dbPassword = String(credentials[credentials.index(after: colonIndex)...])
                    .removingPercentEncoding ?? ""
            } else {
                dbUsername = credentials.removingPercentEncoding ?? credentials
            }

            if let slashIndex = afterAt.firstIndex(of: "/") {
                dbHostPort = String(afterAt[afterAt.startIndex..<slashIndex])
                database = String(afterAt[afterAt.index(after: slashIndex)...])
            } else {
                dbHostPort = afterAt
            }
        } else {
            if let slashIndex = dbPart.firstIndex(of: "/") {
                dbHostPort = String(dbPart[dbPart.startIndex..<slashIndex])
                database = String(dbPart[dbPart.index(after: slashIndex)...])
            } else {
                dbHostPort = dbPart
            }
        }

        var host: String
        var port: Int?
        if let (h, p) = parseHostPort(dbHostPort) {
            host = h
            port = p
        } else {
            host = dbHostPort
        }

        if dbType == .mssql {
            host = instanceHost(host.removingPercentEncoding ?? host, port: port, type: dbType)
        }
        guard !holdsJDBCProperties(host, type: dbType) else { return .failure(.invalidURL) }
        if host.isEmpty {
            host = "127.0.0.1"
        }

        let ext = parseSSHQueryString(queryString, dbType: dbType)
        let sslMode = ext.resolvedSSLMode(for: dbType, port: port ?? dbType.defaultPort, schemeMode: schemeMode)
        let explicitPort = port
        port = isSrv ? nil : significantPort(port, for: dbType, sslMode: sslMode)
        let tls = ImportedTLS(sslMode: sslMode, disablesTLS: ext.disablesTLS, sslFingerprint: ext.sslFingerprint, type: dbType)
        let catalogPath = databasePath(database, type: dbType, percentEncoded: true)
        database = catalogPath.database

        // Oracle-specific: path component is the service name, not the database name
        var oracleServiceName: String?
        if dbType == .oracle && !database.isEmpty {
            oracleServiceName = database
            database = ""
        }

        var redisDatabase: Int?
        if dbType == .redis {
            switch redisDatabaseIndex(fromPath: database) {
            case .success(let index):
                redisDatabase = index
                database = ""
            case .failure(let error):
                return .failure(error)
            }
        }

        return .success(ParsedConnectionURL(
            type: dbType,
            host: host,
            port: port,
            database: database,
            username: dbUsername,
            password: dbPassword,
            sslMode: tls.sslMode,
            disablesTLS: tls.disablesTLS,
            authSource: ext.authSource,
            sshHost: sshHost,
            sshPort: sshPort,
            sshUsername: sshUsername,
            sshPassword: sshPassword,
            usePrivateKey: ext.usePrivateKey,
            useSSHAgent: ext.useSSHAgent,
            sshNoAuth: ext.sshNoAuth,
            agentSocket: ext.agentSocket,
            connectionName: ext.connectionName,
            redisDatabase: redisDatabase,
            statusColor: ext.statusColor,
            envTag: ext.envTag,
            schema: ext.schema,
            tableName: ext.tableName,
            isView: ext.isView,
            filterColumn: ext.filterColumn,
            filterOperation: ext.filterOperation,
            filterValue: ext.filterValue,
            filterCondition: ext.filterCondition,
            oracleServiceName: oracleServiceName,
            safeModeLevel: ext.safeModeLevel,
            useSrv: isSrv,
            mongoQueryParams: ext.mongoQueryParams,
            multiHost: nil,
            additionalFields: tls.additionalFields.merging(catalogPath.fields) { current, _ in current }
                .merging(quackFields(type: dbType, host: host, port: explicitPort, alias: database)) { current, _ in current }
        ))
    }

    // MARK: - Multi-Host MongoDB Parsing

    private static func parseMultiHostMongoDB(
        _ afterScheme: String,
        dbType: DatabaseType,
        schemeMode: SSLMode?
    ) -> ParsedConnectionURL? {
        var mainPart = afterScheme
        var queryString: String?
        if let questionIndex = afterScheme.firstIndex(of: "?") {
            mainPart = String(afterScheme[afterScheme.startIndex..<questionIndex])
            queryString = String(afterScheme[afterScheme.index(after: questionIndex)...])
        }

        var authority = mainPart
        var database = ""
        if let slashIndex = mainPart.firstIndex(of: "/") {
            authority = String(mainPart[mainPart.startIndex..<slashIndex])
            database = String(mainPart[mainPart.index(after: slashIndex)...])
                .removingPercentEncoding ?? String(mainPart[mainPart.index(after: slashIndex)...])
        }

        var credentials = ""
        var hostPortion = authority
        if let atIndex = authority.lastIndex(of: "@") {
            credentials = String(authority[authority.startIndex..<atIndex])
            hostPortion = String(authority[authority.index(after: atIndex)...])
        }

        guard hostPortion.contains(",") else { return nil }

        var username = ""
        var password = ""
        if !credentials.isEmpty {
            if let colonIndex = credentials.firstIndex(of: ":") {
                username = String(credentials[credentials.startIndex..<colonIndex])
                    .removingPercentEncoding ?? ""
                password = String(credentials[credentials.index(after: colonIndex)...])
                    .removingPercentEncoding ?? ""
            } else {
                username = credentials.removingPercentEncoding ?? ""
            }
        }

        let multiHost = hostPortion

        let firstSegment = hostPortion.split(separator: ",").first.map(String.init) ?? hostPortion
        let hostParts = firstSegment.split(separator: ":", maxSplits: 1)
        let firstHost = String(hostParts[0]).removingPercentEncoding ?? String(hostParts[0])
        let firstPort: Int? = hostParts.count > 1 ? Int(hostParts[1]) : nil

        let ext = parseQueryItems(queryString.map { queryItems($0) }, dbType: dbType)

        return ParsedConnectionURL(
            type: dbType,
            host: firstHost,
            port: firstPort,
            database: database,
            username: username,
            password: password,
            sslMode: ext.resolvedSSLMode(for: dbType, port: firstPort ?? dbType.defaultPort, schemeMode: schemeMode),
            disablesTLS: ext.disablesTLS,
            authSource: ext.authSource,
            sshHost: nil,
            sshPort: nil,
            sshUsername: nil,
            sshPassword: nil,
            usePrivateKey: nil,
            useSSHAgent: nil,
            sshNoAuth: nil,
            agentSocket: nil,
            connectionName: ext.connectionName,
            redisDatabase: nil,
            statusColor: ext.statusColor,
            envTag: ext.envTag,
            schema: ext.schema,
            tableName: ext.tableName,
            isView: ext.isView,
            filterColumn: ext.filterColumn,
            filterOperation: ext.filterOperation,
            filterValue: ext.filterValue,
            filterCondition: ext.filterCondition,
            oracleServiceName: nil,
            safeModeLevel: ext.safeModeLevel,
            useSrv: false,
            mongoQueryParams: ext.mongoQueryParams,
            multiHost: multiHost,
            additionalFields: [:]
        )
    }

    // MARK: - Query Parameter Helpers

    private struct ExtendedParams {
        var sslMode: SSLMode?
        var disablesTLS = false
        var requestsTLS = false
        var sslFingerprint: String?
        var tlsVerification: SSLMode?
        var user: String?
        var password: String?
        var authSource: String?
        var connectionName: String?
        var usePrivateKey: Bool?
        var useSSHAgent: Bool?
        var sshNoAuth: Bool?
        var agentSocket: String?
        var statusColor: String?
        var envTag: String?
        var schema: String?
        var tableName: String?
        var isView = false
        var filterColumn: String?
        var filterOperation: String?
        var filterValue: String?
        var filterCondition: String?
        var safeModeLevel: Int?
        var mongoQueryParams: [String: String] = [:]

        func resolvedSSLMode(for type: DatabaseType, port: Int, schemeMode: SSLMode?) -> SSLMode? {
            if let sslMode { return sslMode }
            guard !disablesTLS else { return nil }
            let portImpliesTLS = type.impliedSSLMode(forPort: port) != nil
            guard schemeMode != nil || requestsTLS || portImpliesTLS else { return nil }
            if let mode = tlsVerification ?? schemeMode { return mode }
            return requestsTLS ? type.sslModeWhenTLSEnabled : nil
        }
    }

    private struct ImportedTLS {
        let sslMode: SSLMode?
        let disablesTLS: Bool
        let additionalFields: [String: String]

        init(sslMode: SSLMode?, disablesTLS: Bool, sslFingerprint: String?, type: DatabaseType) {
            switch type {
            case .etcd:
                self.sslMode = nil
                self.disablesTLS = false
                self.additionalFields = [
                    EtcdTLSModeField.fieldId: EtcdTLSModeField.fieldValue(for: sslMode ?? .disabled)
                ]
            // Only quack:// reaches here; duckdb:// is a file path.
            case .duckdb:
                self.sslMode = nil
                self.disablesTLS = false
                self.additionalFields = DuckDBSSLModeField.fields(
                    for: sslMode, disablesTLS: disablesTLS, fingerprint: sslFingerprint
                )
            default:
                self.sslMode = sslMode
                self.disablesTLS = disablesTLS
                self.additionalFields = [:]
            }
        }
    }

    // Items stay percent-encoded. A bare `=` keeps its empty name instead of indexing past an empty split.
    private static func queryItems(_ queryString: String) -> [URLQueryItem] {
        queryString.split(separator: "&").map { param in
            let pair = param.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            return URLQueryItem(name: String(pair[0]), value: pair.count > 1 ? String(pair[1]) : "")
        }
    }

    // Takes the items still percent-encoded, as every path hands them over, so applyQueryParam decodes each once.
    private static func parseQueryItems(_ queryItems: [URLQueryItem]?, dbType: DatabaseType? = nil) -> ExtendedParams {
        var ext = ExtendedParams()
        guard let queryItems else { return ext }
        for item in queryItems {
            guard let value = item.value, !value.isEmpty else { continue }
            applyQueryParam(key: item.name, value: value, to: &ext, dbType: dbType)
        }
        return ext
    }

    private static func parseSSHQueryString(_ queryString: String?, dbType: DatabaseType? = nil) -> ExtendedParams {
        var ext = ExtendedParams()
        guard let queryString else { return ext }
        let params = queryString.split(separator: "&", omittingEmptySubsequences: true)
        for param in params {
            let parts = param.split(separator: "=", maxSplits: 1)
            guard let encodedKey = parts.first, parts.count > 1 else { continue }
            let key = String(encodedKey)
            let value = String(parts[1])
            let keyStr = (key.removingPercentEncoding ?? key).lowercased()
            if keyStr == "useprivatekey" {
                ext.usePrivateKey = value.lowercased() == "true"
                continue
            }
            if keyStr == "usesshagent" {
                ext.useSSHAgent = value.lowercased() == "true"
                continue
            }
            if keyStr == "sshnoauth" {
                ext.sshNoAuth = value.lowercased() == "true"
                continue
            }
            if keyStr == "agentsocket" {
                ext.agentSocket = value.removingPercentEncoding ?? value
                continue
            }
            applyQueryParam(key: key, value: value, to: &ext, dbType: dbType)
        }
        return ext
    }

    // `key` and `encoded` arrive percent-encoded and are decoded here once. A value the app writes form-style reads `+`
    // as a space, so a literal `+` in it is `%2B`.
    private static func applyQueryParam(key encodedKey: String, value encoded: String, to ext: inout ExtendedParams, dbType: DatabaseType? = nil) {
        let rawKey = encodedKey.removingPercentEncoding ?? encodedKey
        let key = rawKey.lowercased()
        let value = encoded.removingPercentEncoding ?? encoded
        let formValue = encoded.replacingOccurrences(of: "+", with: " ").removingPercentEncoding ?? value
        switch key {
        case "sslmode":
            if let mode = parseSSLMode(value) {
                ext.sslMode = mode
            } else if let verification = parseTLSVerification(value) {
                ext.tlsVerification = verification
            }
        // Quack's own name for a pinned certificate, which no sslmode value expresses.
        case "ssl_fingerprint" where dbType == .duckdb:
            ext.sslFingerprint = value
        case "sslverification":
            if let verification = parseTLSVerification(value) {
                ext.tlsVerification = verification
            }
        case "authsource":
            ext.authSource = value
        case "user" where dbType != .mongodb:
            ext.user = value
        case "password" where dbType != .mongodb:
            ext.password = value
        case "statuscolor":
            ext.statusColor = value
        case "env", "enviroment", "environment":
            ext.envTag = formValue
        case "schema":
            ext.schema = value
        case "table":
            ext.tableName = formValue
        case "name":
            ext.connectionName = formValue
        case "view":
            ext.tableName = formValue
            ext.isView = true
        case "column":
            ext.filterColumn = value
        case "operation", "operator":
            ext.filterOperation = value
        case "value":
            ext.filterValue = formValue
        case "condition", "raw", "query":
            ext.filterCondition = formValue
        case "tlsmode":
            if ext.sslMode == nil, let intValue = Int(value) {
                ext.sslMode = parseTlsModeInteger(intValue)
            }
        case "tls", "ssl":
            switch value.lowercased() {
            case "true", "1", "require", "required":
                ext.requestsTLS = true
                ext.disablesTLS = false
            case "false", "0":
                ext.disablesTLS = true
                ext.requestsTLS = false
            default:
                break
            }
        case "authmechanism":
            ext.mongoQueryParams["authMechanism"] = value
        case "replicaset":
            ext.mongoQueryParams["replicaSet"] = value
        case "safemodelevel":
            ext.safeModeLevel = Int(value)
        default:
            if dbType == .mongodb {
                ext.mongoQueryParams[rawKey] = value
            }
        }
    }

    // MARK: - Host/Port Parsing

    private static func redisDatabaseIndex(fromPath path: String) -> Result<Int?, ConnectionURLParseError> {
        guard !path.isEmpty else { return .success(nil) }
        guard let index = RedisDatabaseIndex.selectableIndex(path) else {
            return .failure(.invalidRedisDatabaseIndex(path))
        }
        return .success(index)
    }

    /// Parse a host:port string, handling IPv6 bracket notation ([::1]:port).
    /// Returns nil if the string is empty or contains only a bare host with no port.
    private static func parseHostPort(_ hostPort: String) -> (host: String, port: Int?)? {
        guard !hostPort.isEmpty else { return nil }

        if hostPort.hasPrefix("["), let closeBracket = hostPort.firstIndex(of: "]") {
            let host = String(hostPort[hostPort.index(after: hostPort.startIndex)..<closeBracket])
            let afterBracket = hostPort.index(after: closeBracket)
            if afterBracket < hostPort.endIndex, hostPort[afterBracket] == ":" {
                let port = Int(hostPort[hostPort.index(after: afterBracket)...])
                return (host, port)
            }
            return (host, nil)
        }

        if let colonIndex = hostPort.lastIndex(of: ":") {
            let host = String(hostPort[hostPort.startIndex..<colonIndex])
            let port = Int(hostPort[hostPort.index(after: colonIndex)...])
            return (host, port)
        }

        return (hostPort, nil)
    }

    private static func significantPort(_ port: Int?, for type: DatabaseType, sslMode: SSLMode?) -> Int? {
        guard let port, port != type.portWhenOmitted(tlsEnabled: (sslMode ?? .disabled) != .disabled) else {
            return nil
        }
        return port
    }

    private static func parseSSLMode(_ value: String) -> SSLMode? {
        switch value.lowercased().replacingOccurrences(of: "_", with: "-") {
        case "disable", "disabled":
            return .disabled
        case "prefer", "preferred":
            return .preferred
        case "require", "required":
            return .required
        case "verify-ca":
            return .verifyCa
        case "verify-full", "verify-identity":
            return .verifyIdentity
        default:
            return nil
        }
    }

    private static func parseTLSVerification(_ value: String) -> SSLMode? {
        switch value.lowercased() {
        case "full", "strict":
            return .verifyIdentity
        case "ca":
            return .verifyCa
        case "none":
            return .required
        default:
            return nil
        }
    }

    private static func schemeWithoutJDBCPrefix(_ scheme: String) -> String {
        guard scheme.hasPrefix(jdbcPrefix), resolveDBType(from: scheme) == nil else { return scheme }
        let subprotocol = String(scheme.dropFirst(jdbcPrefix.count))
        return resolveDBType(from: subprotocol) == nil ? scheme : subprotocol
    }

    private static func parseTlsModeInteger(_ value: Int) -> SSLMode? {
        switch value {
        case 0: return .disabled
        case 1: return .preferred
        case 2: return .required
        case 3: return .verifyCa
        case 4: return .verifyIdentity
        default: return nil
        }
    }

    internal static func connectionColor(fromHex hex: String) -> ConnectionColor {
        let cleaned = hex.hasPrefix("#") ? String(hex.dropFirst()) : hex
        guard cleaned.count == 6, let hexInt = UInt32(cleaned, radix: 16) else {
            return .none
        }

        let r = Int((hexInt >> 16) & 0xFF)
        let g = Int((hexInt >> 8) & 0xFF)
        let b = Int(hexInt & 0xFF)

        let palette: [(ConnectionColor, Int, Int, Int)] = [
            (.red, 255, 59, 48),
            (.orange, 255, 149, 0),
            (.yellow, 255, 204, 0),
            (.green, 52, 199, 89),
            (.blue, 0, 122, 255),
            (.purple, 175, 82, 222),
            (.pink, 255, 45, 85),
            (.gray, 142, 142, 147)
        ]

        var bestColor: ConnectionColor = .none
        var bestDistance = Int.max
        for (color, pr, pg, pb) in palette {
            let dr = r - pr
            let dg = g - pg
            let db = b - pb
            let distance = dr * dr + dg * dg + db * db
            if distance < bestDistance {
                bestDistance = distance
                bestColor = color
            }
        }

        return bestColor
    }

    // `env=` names the connection's environment; a name that is none of them leaves it unset.
    internal static func environment(named name: String) -> ConnectionEnvironment? {
        switch name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "production", "prod":
            return .production
        case "staging", "stage":
            return .staging
        case "development", "dev":
            return .development
        case "local":
            return .local
        default:
            return nil
        }
    }
}
