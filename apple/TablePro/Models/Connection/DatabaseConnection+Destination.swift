//
//  DatabaseConnection+Destination.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig

extension DatabaseConnection {
    // Device-local transports stay out: a Replace restores them and sync never carries them. A tunnel preset counts only
    // on a shared row, so moving it asks again while this Mac's own rows keep the approvals recorded without it.
    var destination: ConnectionDestination {
        var fields = additionalFields
        fields[Self.tunnelPresetFieldKey] = isSharedRow ? tunnelPresetDestination : nil
        return ConnectionDestination(
            type: type.rawValue,
            host: host,
            port: port,
            transport: destinationTransport,
            tunnel: destinationTunnel,
            additionalFields: fields
        )
    }

    // A stored field under this key never counts.
    static let tunnelPresetFieldKey = "tablepro.tunnelCommandPreset"

    // Length-prefixed so no value forges the next; a tag never as the instance it resolved to; no custom command.
    var tunnelPresetDestination: String? {
        guard let config = resolvedTunnelCommandConfig else { return nil }
        let trimmed = { (value: String) in value.trimmingCharacters(in: .whitespacesAndNewlines) }
        let members: [String]
        switch config.method {
        case .kubectl:
            members = [
                config.method.rawValue,
                trimmed(config.kubernetesResource),
                trimmed(config.kubernetesNamespace),
                trimmed(config.kubernetesContext)
            ]
        case .awsSSM:
            let target = switch config.awsTargetKind {
            case .instance: [SSMTargetKind.instance.rawValue, trimmed(config.awsTarget)]
            case .tag: [SSMTargetKind.tag.rawValue, trimmed(config.awsTagKey), trimmed(config.awsTagValue)]
            }
            members = [config.method.rawValue] + target + [trimmed(config.awsProfile), trimmed(config.awsRegion)]
        case .custom:
            return nil
        }
        return members.map { String($0.utf8.count) + ":" + $0 }.joined()
    }

    // Read through the linked SSH profile as it stands now, which is where the next connect dials.
    @MainActor var dialedDestination: ConnectionDestination {
        SSHProfileStorage.shared.refreshingLinkedProfile(self).destination
    }

    // The SSH server and jump hosts this copy names, in order. A profile counts by its servers, never its id.
    var destinationTunnel: ConnectionDestination.Tunnel {
        let config = resolvedSSHConfig
        guard config.enabled else { return .none }
        return .ssh(
            server: ConnectionDestination.Endpoint(host: config.host, port: config.port),
            jumps: config.jumpHosts.map { ConnectionDestination.Endpoint(host: $0.host, port: $0.port) }
        )
    }

    // A database file this Mac opens for the row: a file engine's database, and DuckDB's and libSQL's file in their
    // local mode, on those engines only. MotherDuck's `md:`, a server URL, memory and a file the SSH server holds are not here.
    var localDatabaseFiles: [String] {
        var paths: [String] = []
        if PluginMetadataRegistry.shared.snapshot(for: type)?.connectionMode == .fileBased,
           !resolvedSSHConfig.forwardsRemoteFile,
           let path = Self.localPath(database) {
            paths.append(path)
        }
        // Only the engine that reads a file field: another engine's row never names one in place of its server.
        let fileFields: [(engines: [DatabaseType], file: String, mode: String)] = [
            ([.duckdb], "duckdbFilePath", "duckdbMode"),
            ([.libsql, .turso], "libsqlFilePath", "libsqlMode"),
        ]
        for field in fileFields where field.engines.contains(type) && (additionalFields[field.mode] ?? "local") == "local" {
            if let path = Self.localPath(additionalFields[field.file]) {
                paths.append(path)
            }
        }
        var seen: Set<String> = []
        return paths.filter { seen.insert($0).inserted }
    }

    // A path names a file here unless it is MotherDuck's `md:`, a server URL or memory; one from the root or the home
    // folder always does.
    static func localPath(_ value: String?) -> String? {
        guard let path = value?.trimmingCharacters(in: .whitespacesAndNewlines), !path.isEmpty else { return nil }
        if path.hasPrefix("/") || path.hasPrefix("~") { return path }
        let lowered = path.lowercased()
        let remote = path == ":memory:"
            || ["md:", "libsql://", "http://", "https://", "ws://", "wss://"].contains { lowered.hasPrefix($0) }
        return remote ? nil : path
    }

    // The file a file engine opens; otherwise host and port first, then every other server or project the connection
    // may sign in to, so a prompt never hides the real host behind a value the engine ignores, or a server behind
    // "(+N more)". Where plugin fields name the server, as DuckDB's Remote fields do, they stand in for Host, which
    // nothing dials. Each server is named without a URL's userinfo, query or fragment.
    var destinationSummary: String {
        if let file = localDatabaseFiles.first {
            return file
        }
        var servers: [String]
        if activeServerEndpointFields != nil {
            let server = serverEndpoint
            servers = [HostListEndpoint(host: ConnectionDestinationText.shown(server.host), port: server.port).entry]
        } else if hostIsPlaceholder, pluginServerAddress != nil {
            // Only a server a field names proves the placeholder unused: Snowflake falls back to Host for its account.
            servers = []
        } else {
            // Named before the port joins it: a user and password hold a `:`, which would bracket the host as IPv6.
            let named = ConnectionDestinationText.shown(host)
            servers = [host.isEmpty || host.hasPrefix("/") ? endpointDescription : HostListEndpoint(host: named, port: port).entry]
        }
        let account = (additionalFields["snowflakeAccount"] ?? "").trimmingCharacters(in: .whitespaces)
        if type.pluginTypeId == "Snowflake", !account.isEmpty {
            servers.append(account)
        }
        servers += activeHostListFieldIds.flatMap { fieldId in
            (additionalFields[fieldId] ?? "").split(separator: ",")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
        }
        servers += activeDestinationFieldIds
            .map { (additionalFields[$0] ?? "").trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        if servers.isEmpty {
            servers = [endpointDescription]
        }
        var seen: Set<String> = []
        let server = servers.map(ConnectionDestinationText.shown)
            .filter { seen.insert($0).inserted }
            .joined(separator: ", ")
        let ssh = resolvedSSHConfig
        guard ssh.enabled, !ssh.host.isEmpty, opensSSHServer else { return server }
        return String(
            format: String(localized: "%1$@ through the SSH server %2$@"),
            server,
            ConnectionDestinationText.shown("\(ssh.host):\(ssh.port ?? 22)")
        )
    }

    // The catalog's destinations this engine reads with these settings, in form order. Host lists and server fields are
    // named above. An engine with no declared fields names every destination it carries.
    var activeDestinationFieldIds: [String] {
        let declared = PluginMetadataRegistry.shared.snapshot(for: type)?.connection.additionalConnectionFields ?? []
        guard !declared.isEmpty else {
            return additionalFields.keys
                .filter { ConnectionFieldCatalog.trust(of: $0) == .destination }
                .sorted()
        }
        let serverFieldIds = activeServerEndpointFields.map { [$0.hostFieldId, $0.portFieldId] } ?? []
        return declared.compactMap { field -> String? in
            if case .hostList = field.fieldType { return nil }
            guard !serverFieldIds.contains(field.id),
                  ConnectionFieldCatalog.trust(of: field.id) == .destination,
                  declared.isVisible(field, forValues: additionalFields)
            else { return nil }
            return field.id
        }
    }

    // A stored SSH server the connect goes around, because the driver dials no forwarded port, is not part of the route.
    private var opensSSHServer: Bool {
        enabledTunnelKinds.contains { $0 == .ssh || $0 == .remoteFile || $0 == .remoteDatabaseSession }
    }

    private var destinationTransport: ConnectionDestination.Transport {
        switch sslConfig.mode {
        case .disabled, .preferred, .required: return .unverified
        case .verifyCa: return .verifyCA
        case .verifyIdentity: return .verifyIdentity
        }
    }
}
