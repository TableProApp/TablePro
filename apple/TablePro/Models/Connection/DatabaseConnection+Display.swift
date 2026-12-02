//
//  DatabaseConnection+Display.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig

extension DatabaseConnection {
    var connectionSubtitle: String {
        var subtitle = endpointDescription
        if let database = databaseDescriptor {
            let isPath = subtitle.hasPrefix("/") || subtitle.hasPrefix("~")
            subtitle = isPath
                ? String(format: String(localized: "%1$@ on %2$@"), database, subtitle)
                : subtitle + "/" + database
        }
        if let via = sshViaDescriptor {
            subtitle += " " + via
        }
        return subtitle
    }

    var endpointDescription: String {
        if let remote = remoteFileOrigin {
            return remote
        }
        // A file engine saves Host as localhost, which its driver never reads.
        if let file = localDatabaseFiles.first {
            return (file as NSString).abbreviatingWithTildeInPath
        }
        if let socketPath = sshForwardUnixSocketPath, resolvedSSHConfig.enabled {
            return (socketPath as NSString).abbreviatingWithTildeInPath
        }
        if let socketPath = localSocketFile {
            return (socketPath as NSString).abbreviatingWithTildeInPath
        }
        // A DuckDB Remote row's built-in Host is a placeholder the driver never reads.
        if activeServerEndpointFields != nil {
            let server = serverEndpoint
            return server.port == type.defaultPort ? server.host : "\(server.host):\(server.port)"
        }
        if let hostList = hostListDescription {
            return hostList
        }
        if let destination = pluginDestinationDescription {
            return destination
        }
        if host.isEmpty || hostIsPlaceholder {
            let trimmed = database.trimmingCharacters(in: .whitespaces)
            return trimmed.isEmpty ? type.rawValue : (trimmed as NSString).abbreviatingWithTildeInPath
        }
        if host.hasPrefix("/") {
            return (host as NSString).abbreviatingWithTildeInPath
        }
        return hostWithOptionalPort
    }

    /// A connection that names its servers in a host list has no single Host to show, and the
    /// field it uses depends on its own settings: Redis has one list for Sentinel and another for
    /// Cluster. Without this a Sentinel connection reads as just "Redis" in the connection list.
    private var hostListDescription: String? {
        for fieldId in activeHostListFieldIds {
            guard let raw = additionalFields[fieldId]?.nilIfEmpty else { continue }
            let entries = raw.split(separator: ",")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
            guard let first = entries.first else { continue }
            guard entries.count > 1 else { return first }
            return String(format: String(localized: "%@ (+%d more)"), first, entries.count - 1)
        }
        return nil
    }

    private var databaseDescriptor: String? {
        guard activeServerEndpointFields == nil, localDatabaseFiles.isEmpty else { return nil }
        let namesServer = (!host.isEmpty && !hostIsPlaceholder) || pluginDestinationDescription != nil
        guard namesServer || hostListDescription != nil || localSocketPath != nil else { return nil }
        switch type.pathFieldRole {
        case .database, .serviceName:
            let trimmed = database.trimmingCharacters(in: .whitespaces)
            return trimmed.isEmpty ? nil : trimmed
        case .databaseIndex:
            guard let index = redisDatabase else { return nil }
            return String(index)
        case .filePath:
            return nil
        @unknown default:
            return nil
        }
    }

    // An engine that reaches its database through an SDK, a URL or a file never dials Host, which its editor fills with
    // the type's default when the field is hidden.
    var hostIsPlaceholder: Bool {
        guard let mode = PluginMetadataRegistry.shared.snapshot(for: type)?.connectionMode, mode != .network else { return false }
        return host == (type.defaultHost ?? "localhost")
    }

    // Where an API engine's own fields send it: a URL or an emulator before an account, project or region.
    var pluginDestinationDescription: String? {
        guard PluginMetadataRegistry.shared.snapshot(for: type)?.connectionMode == .apiOnly else { return nil }
        if let server = defaultServerAddress {
            return server
        }
        // A URL that does not parse can carry credentials, so only a plain name is shown as typed.
        return pluginServerAddress ?? pluginDestinationValues.first { !$0.contains("://") && !$0.contains("@") }
    }

    // A server address one of the engine's own fields holds, which its driver dials in place of Host.
    var pluginServerAddress: String? {
        pluginDestinationValues.lazy.compactMap(Self.serverAddress(in:)).first
    }

    // Attached databases open beside the main one; they never say where the connection goes.
    private var pluginDestinationValues: [String] {
        activeDestinationFieldIds
            .filter { $0 != AttachedDatabaseList.fieldId }
            .compactMap { additionalFields[$0]?.trimmingCharacters(in: .whitespaces).nilIfEmpty }
    }

    private struct DefaultServer {
        let type: DatabaseType
        let mode: (field: String, value: String)
        let endpointField: String
        let address: String
    }

    // A mode whose driver dials a fixed server while its endpoint field is empty, as its plugin defaults it.
    private static let defaultServers = [
        DefaultServer(type: .dynamodb, mode: ("awsAuthMethod", "local"), endpointField: "awsEndpointUrl", address: "localhost:8000"),
    ]

    private var defaultServerAddress: String? {
        Self.defaultServers.first { entry in
            entry.type == type
                && additionalFields[entry.mode.field] == entry.mode.value
                && (additionalFields[entry.endpointField] ?? "").trimmingCharacters(in: .whitespaces).isEmpty
        }?.address
    }

    // A URL shows its host, and its port when it is not the scheme's own, the way Host and Port show.
    static func serverAddress(in value: String) -> String? {
        if let components = URLComponents(string: value), let scheme = components.scheme?.lowercased(),
           let host = components.host, !host.isEmpty {
            guard let port = components.port, port != schemePorts[scheme] else { return host }
            return HostListEndpoint(host: host, port: port).entry
        }
        guard let separator = value.lastIndex(of: ":"),
              let port = Int(value[value.index(after: separator)...]), (1...65_535).contains(port),
              !value[..<separator].isEmpty, !value.contains("/"), !value.contains("@") else { return nil }
        return value
    }

    private static let schemePorts: [String: Int] = ["http": 80, "ws": 80, "https": 443, "wss": 443, "libsql": 443]

    private var hostWithOptionalPort: String {
        port == type.defaultPort ? host : "\(host):\(port)"
    }

    private var sshViaDescriptor: String? {
        let ssh = resolvedSSHConfig
        guard ssh.enabled, !ssh.host.isEmpty else { return nil }
        guard !ssh.forwardsRemoteFile else { return nil }
        // A stored tunnel the driver would go around is not opened, so the row must not name it.
        guard enabledTunnelKinds.contains(.ssh) else { return nil }
        return String(format: String(localized: "via %@"), ssh.host)
    }

    /// `user@host:/path` for a connection whose database file lives on an SSH server.
    ///
    /// It replaces the endpoint rather than sitting beside it, because the alternative is a row
    /// that reads exactly like a local file. Someone who cannot tell the two apart at a glance can
    /// edit production believing they are editing a copy on their own disk.
    var remoteFileOrigin: String? {
        let ssh = resolvedSSHConfig
        guard ssh.forwardsRemoteFile else { return nil }
        let account = ssh.username.isEmpty ? ssh.host : "\(ssh.username)@\(ssh.host)"
        return "\(account):\(ssh.remoteFilePath)"
    }
}
