import Foundation
import os
import TableProFFI
import TableProImport
import TableProPluginKit

internal enum DeeplinkError: Error, LocalizedError, Equatable {
    case unknownScheme(String)
    case unknownHost(String)
    case malformedPath(String)
    case missingRequiredParam(String)
    case invalidParameter(String)
    case invalidUUID(String)
    case sqlTooLong(Int, limit: Int)
    case unsupportedDatabaseType(String)
    case invalidConnection(String)

    internal var errorDescription: String? {
        switch self {
        case .unknownScheme(let scheme):
            return String(format: String(localized: "Unknown URL scheme: %@"), scheme)
        case .unknownHost(let host):
            return String(format: String(localized: "Unknown deep link host: %@"), host)
        case .malformedPath(let path):
            return String(format: String(localized: "Malformed deep link path: %@"), path)
        case .missingRequiredParam(let name):
            return String(format: String(localized: "Missing required parameter: %@"), name)
        case .invalidParameter(let name):
            return String(format: String(localized: "Invalid parameter: %@"), name)
        case .invalidUUID(let raw):
            return String(format: String(localized: "Invalid UUID: %@"), raw)
        case .sqlTooLong(let length, let limit):
            return String(
                format: String(localized: "SQL is too long: %d characters (limit %d)"),
                length, limit
            )
        case .unsupportedDatabaseType(let raw):
            return String(format: String(localized: "Unsupported database type: %@"), raw)
        case .invalidConnection(let detail):
            return String(format: String(localized: "This connection link could not be read: %@"), detail)
        }
    }
}

internal enum DeeplinkParser {
    internal static let sqlLengthLimit = 51_200

    private static let logger = Logger(subsystem: "com.TablePro", category: "DeeplinkParser")

    internal static func parse(_ url: URL) -> Result<LaunchIntent, DeeplinkError> {
        guard url.scheme == "tablepro" else {
            return .failure(.unknownScheme(url.scheme ?? ""))
        }
        let host = url.host(percentEncoded: false) ?? ""
        switch host {
        case "connect":
            return parseConnect(url)
        case "import":
            return parseImport(url)
        case "integrations":
            return parseIntegrations(url)
        case "settings":
            return parseSettings(url)
        case "share":
            return parseSharedLink(url)
        case "acknowledgements":
            return .success(.showAcknowledgements)
        default:
            return .failure(.unknownHost(host))
        }
    }

    private static func parseSharedLink(_ url: URL) -> Result<LaunchIntent, DeeplinkError> {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        guard let token = items.first(where: { $0.name == "token" })?.value, !token.isEmpty else {
            return .failure(.missingRequiredParam("token"))
        }
        guard ShareToken.isValid(token) else {
            return .failure(.invalidParameter("token"))
        }
        return .success(.openSharedLink(token: token))
    }

    // Never fails, so a link to a pane or page added later still opens Settings on an older app.
    // It only navigates: opening a page performs nothing and grants nothing.
    private static func parseSettings(_ url: URL) -> Result<LaunchIntent, DeeplinkError> {
        var segments: [String] = []
        if case .openSettings(let pane, let page)? = try? parseAppLink(link: url.absoluteString) {
            segments = [pane, page].compactMap { $0 }
        }
        let location = SettingsLocation(urlPathSegments: segments)
        if location == nil, let identifier = segments.first {
            logger.notice("Unknown settings pane id \(identifier, privacy: .public), opening the last-used pane")
        }
        return .success(.openSettings(location))
    }

    // The core reads the grammar (core ADR 0122); the app names what failed from the link itself.
    private static func parseConnect(_ url: URL) -> Result<LaunchIntent, DeeplinkError> {
        let link: AppLinkInfo
        do {
            link = try parseAppLink(link: url.absoluteString)
        } catch {
            return .failure(connectFailure(error, url: url))
        }
        switch link {
        case .openConnection(let connectionId):
            return connection(connectionId).map { .openConnection($0) }
        case .openTable(let connectionId, let database, let schema, let table):
            return connection(connectionId).map {
                .openTable(connectionId: $0, database: database, schema: schema, table: table, isView: false)
            }
        case .openQuery(let connectionId, let sql):
            return connection(connectionId).map { .openQuery(connectionId: $0, sql: sql) }
        case .openSettings, .startMcpServer:
            return .failure(.malformedPath(url.path))
        }
    }

    private static func connection(_ id: String) -> Result<UUID, DeeplinkError> {
        UUID(uuidString: id).map { .success($0) } ?? .failure(.invalidUUID(id))
    }

    private static func connectFailure(_ error: Error, url: URL) -> DeeplinkError {
        guard case CoreError.Failed(let info) = error else { return .malformedPath(url.path) }
        switch info.code {
        case "link.invalid_id":
            return .invalidUUID(pathSegments(url).first ?? "")
        case "link.missing_sql":
            return .missingRequiredParam("sql")
        case "link.sql_too_long":
            let sql = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first { $0.name == "sql" }?.value ?? ""
            return .sqlTooLong((sql as NSString).length, limit: sqlLengthLimit)
        default:
            return .malformedPath(url.path)
        }
    }

    // Pairing stays the app's; the core reads start-mcp and refuses any other path.
    private static func parseIntegrations(_ url: URL) -> Result<LaunchIntent, DeeplinkError> {
        if pathSegments(url).first == "pair" {
            return parsePair(url)
        }
        guard case .startMcpServer? = try? parseAppLink(link: url.absoluteString) else {
            return .failure(.malformedPath(url.path))
        }
        return .success(.startMCPServer)
    }

    private static func parsePair(_ url: URL) -> Result<LaunchIntent, DeeplinkError> {
        guard let queryItems = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
        else {
            return .failure(.missingRequiredParam("client"))
        }
        func value(_ key: String) -> String? {
            queryItems.first(where: { $0.name == key })?.value
        }

        guard let clientName = value("client"), !clientName.isEmpty else {
            return .failure(.missingRequiredParam("client"))
        }
        guard let challenge = value("challenge"), !challenge.isEmpty else {
            return .failure(.missingRequiredParam("challenge"))
        }
        guard let redirectRaw = value("redirect"), !redirectRaw.isEmpty,
              let redirectURL = URL(string: redirectRaw) else {
            return .failure(.missingRequiredParam("redirect"))
        }

        let scopes = value("scopes")?.nilIfEmpty

        let state = value("state")
        if let state, state.utf8.count > PairingRequest.maximumStateBytes {
            return .failure(.invalidParameter("state"))
        }

        let responseMode: PairingResponseMode
        if queryItems.contains(where: { $0.name == "response_mode" }) {
            guard let mode = PairingResponseMode(parameter: value("response_mode") ?? "") else {
                return .failure(.invalidParameter("response_mode"))
            }
            responseMode = mode
        } else {
            responseMode = .legacy
        }

        // Only an absent parameter means every connection; an empty or unreadable one must not widen to all (#2930).
        let connectionIds: Set<UUID>?
        if queryItems.contains(where: { $0.name == "connection-ids" }) {
            let csv = value("connection-ids") ?? ""
            var parsed: Set<UUID> = []
            for rawId in csv.split(separator: ",", omittingEmptySubsequences: false) {
                let trimmed = rawId.trimmingCharacters(in: .whitespaces)
                guard let connectionId = UUID(uuidString: trimmed) else {
                    return .failure(.invalidUUID(trimmed))
                }
                parsed.insert(connectionId)
            }
            connectionIds = parsed
        } else {
            connectionIds = nil
        }

        return .success(.pairIntegration(
            PairingRequest(
                clientName: clientName,
                challenge: challenge,
                redirectURL: redirectURL,
                requestedScopes: scopes,
                requestedConnectionIds: connectionIds,
                state: state,
                responseMode: responseMode
            )
        ))
    }

    private static func parseImport(_ url: URL) -> Result<LaunchIntent, DeeplinkError> {
        guard let queryItems = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
        else {
            return .failure(.missingRequiredParam("name"))
        }
        func value(_ key: String) -> String? {
            queryItems.first(where: { $0.name == key })?.value
        }
        func values(_ key: String) -> [String] {
            queryItems.filter { $0.name == key }.compactMap { $0.value }
        }

        guard let name = value("name"), !name.isEmpty else {
            return .failure(.missingRequiredParam("name"))
        }
        let givenHost = value("host") ?? ""
        guard let typeStr = value("type") else {
            return .failure(givenHost.isEmpty ? .missingRequiredParam("host") : .missingRequiredParam("type"))
        }

        guard let typeId = ConnectionTypeResolver.canonicalTypeId(
            typeStr,
            registeredTypeIds: Set(PluginMetadataRegistry.shared.allRegisteredTypeIds())
        ) else {
            return .failure(.unsupportedDatabaseType(typeStr))
        }
        let dbType = DatabaseType(rawValue: typeId)

        let afItems = queryItems.filter { $0.name.hasPrefix("af_") }
        var fields: [String: String] = [:]
        for item in afItems {
            let fieldKey = String(item.name.dropFirst(3))
            if !fieldKey.isEmpty, let fieldValue = item.value, !fieldValue.isEmpty {
                fields[fieldKey] = fieldValue
            }
        }

        // The generic `af_localSocketPath` form is read too, under the same rules as `socket`.
        let requestedSocket = MySQLLocalSocket.path(in: [
            MySQLLocalSocket.fieldKey: value("socket") ?? fields[MySQLLocalSocket.fieldKey] ?? ""
        ])
        fields.removeValue(forKey: MySQLLocalSocket.fieldKey)
        var port = value("port").flatMap(Int.init) ?? dbType.defaultPort
        var socketPath: String?
        if let requestedSocket, dbType.supportsLocalSocket, value("ssh") != "1" {
            let socket = LocalSocketEndpoint(path: requestedSocket, port: port, type: dbType)
            guard socket.issue == nil else {
                return .failure(.invalidParameter("socket"))
            }
            socketPath = socket.path
            port = socket.port
            fields[MySQLLocalSocket.fieldKey] = socket.path
        }
        let additionalFields: [String: String]? = fields.isEmpty ? nil : fields

        guard !givenHost.isEmpty || socketPath != nil else {
            return .failure(.missingRequiredParam("host"))
        }
        let host = givenHost.isEmpty ? "localhost" : givenHost
        let username = value("username") ?? ""
        let database = value("database") ?? ""

        let sshConfig: ExportableSSHConfig?
        if value("ssh") == "1" {
            let jumpHosts: [ExportableJumpHost]?
            if let jumpJson = value("sshJumpHosts"),
               let data = jumpJson.data(using: .utf8) {
                jumpHosts = try? JSONDecoder().decode([ExportableJumpHost].self, from: data)
            } else {
                jumpHosts = nil
            }
            sshConfig = ExportableSSHConfig(
                enabled: true,
                host: value("sshHost") ?? "",
                port: value("sshPort").flatMap(Int.init),
                username: value("sshUsername") ?? "",
                authMethod: value("sshAuthMethod") ?? "password",
                privateKeyPath: value("sshPrivateKeyPath") ?? "",
                agentSocketPath: value("sshAgentSocketPath") ?? "",
                jumpHosts: jumpHosts,
                totpMode: value("sshTotpMode"),
                totpAlgorithm: value("sshTotpAlgorithm"),
                totpDigits: value("sshTotpDigits").flatMap(Int.init),
                totpPeriod: value("sshTotpPeriod").flatMap(Int.init),
                remoteFilePath: value("sshRemoteFilePath"),
                remoteFileAccess: value("sshRemoteFileAccess")
            )
        } else {
            sshConfig = nil
        }

        let sslConfig: ExportableSSLConfig?
        if let sslMode = value("sslMode") {
            sslConfig = ExportableSSLConfig(
                mode: sslMode,
                caCertificatePath: value("sslCaCertPath"),
                clientCertificatePath: value("sslClientCertPath"),
                clientKeyPath: value("sslClientKeyPath")
            )
        } else {
            sslConfig = nil
        }

        var settings = ExportableConnection(
            name: name,
            host: host,
            port: port,
            database: database,
            username: username,
            type: dbType.rawValue
        )
        settings.sshConfig = sshConfig
        settings.sslConfig = sslConfig
        settings.color = value("color")
        settings.iconName = value("icon")
        settings.safeModeLevel = value("safeModeLevel")
        settings.aiPolicy = value("aiPolicy")
        settings.connectTimeoutSeconds = value("connectTimeoutSeconds").flatMap(Int.init)
        settings.queryTimeoutSeconds = value("queryTimeoutSeconds").flatMap(Int.init)
        settings.additionalFields = additionalFields
        settings.redisDatabase = value("redisDatabase").flatMap(Int.init)
        settings.startupCommands = value("startupCommands")
        settings.localOnly = value("localOnly") == "1" ? true : nil

        var builder = ConnectionBundleBuilder(appVersion: ConnectionBundleExporter.bundledAppVersion)
        builder.addConnection(
            settings.sanitizedForImport().withoutTunnelCommand(),
            ref: "c1",
            groupPath: nonEmpty(values("groupName")).map { ConnectionBundleBuilder.GroupComponent(name: $0, color: nil) },
            tags: nonEmpty(values("tagName")).map { BundleTag(name: $0, color: nil) }
        )
        do {
            return .success(.importConnection(try builder.build()))
        } catch {
            return .failure(.invalidConnection(error.localizedDescription))
        }
    }

    private static func nonEmpty(_ names: [String]) -> [String] {
        names.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }

    private static func pathSegments(_ url: URL) -> [String] {
        url.pathComponents
            .filter { $0 != "/" }
            .compactMap { $0.removingPercentEncoding }
    }
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
