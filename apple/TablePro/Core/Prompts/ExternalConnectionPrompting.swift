//
//  ExternalConnectionPrompting.swift
//  TablePro
//

import AppKit
import Foundation
import TableProSSHConfig

internal enum ExternalConnectionDecision: Sendable {
    case connect
    case alwaysAllow
    case cancel
}

@MainActor
internal protocol ExternalConnectionPrompting {
    func prompt(
        for connection: DatabaseConnection,
        filter: ConnectionURLFilter?,
        offerAlwaysAllow: Bool
    ) async -> ExternalConnectionDecision
}

@MainActor
internal struct ExternalConnectionAlertPrompt: ExternalConnectionPrompting {
    internal func prompt(
        for connection: DatabaseConnection,
        filter: ConnectionURLFilter?,
        offerAlwaysAllow: Bool
    ) async -> ExternalConnectionDecision {
        let alert = Self.makeAlert(for: connection, filter: filter, offerAlwaysAllow: offerAlwaysAllow)
        let response = await AlertHelper.response(to: alert, in: NSApp.keyWindow)
        return Self.decision(for: AlertHelper.result(of: alert, kind: Self.kind, response: response))
    }

    // An approval: Connect never takes Return, Escape cancels, and "always" is NSAlert's own suppression checkbox.
    static let kind = AlertKind.approval(allow: String(localized: "Connect"), decline: String(localized: "Cancel"))

    static func decision(for result: AlertResult) -> ExternalConnectionDecision {
        guard result.answer == 0 else { return .cancel }
        return result.suppressed ? .alwaysAllow : .connect
    }

    internal static func makeAlert(
        for connection: DatabaseConnection,
        filter: ConnectionURLFilter? = nil,
        offerAlwaysAllow: Bool
    ) -> NSAlert {
        let server = connection.localSocketFile ?? connection.linkedServer.host
        let alert = AlertHelper.makeAlert(AlertContent(
            title: String(
                format: String(localized: "Connect to “%@” from a Link?"),
                LoadableExtensionPrompt.singleLine(server)
            ),
            message: String(
                format: filter == nil
                    ? String(localized: "Another app opened a link to a %@ database. Connect only if you trust where it came from.")
                    : String(
                        localized: "Another app opened a link to a %@ database and a filter on one of its tables. Connect only if you trust where it came from."
                    ),
                connection.type.rawValue
            ),
            kind: kind,
            suppression: offerAlwaysAllow ? String(localized: "Always allow links to this server") : nil
        ))
        // The link's sender wrote every line here, so it is shown whole, scrolled and with invisible characters marked.
        // The filter, which runs on open, comes first, and each field stays on one line, so a padded or multi-line user
        // name can neither push the filter out of view nor draw one that is not there.
        var text = details(for: connection).map(LoadableExtensionPrompt.singleLine).joined(separator: "\n")
        if let filter {
            text = String(localized: "Filter:") + "\n" + filter.displayText + "\n\n" + text
        }
        alert.accessoryView = AlertHelper.revealedTextAccessory(text, for: alert)
        return alert
    }

    private static func details(for connection: DatabaseConnection) -> [String] {
        var details: [String] = [
            connection.localSocketFile.map { String(format: String(localized: "Socket: %@"), $0) }
                ?? serverDetail(for: connection)
        ]
        if !connection.username.isEmpty {
            details.append(String(format: String(localized: "User: %@"), connection.username))
        }
        if !connection.database.isEmpty {
            details.append(String(format: String(localized: "Database: %@"), connection.database))
        }
        details.append(contentsOf: sshDetails(for: connection))
        details.append(contentsOf: transportDetails(for: connection))
        return details
    }

    // An engine reached by a URL or an account has no default port, and its port is 0 unless the address names one.
    private static func serverDetail(for connection: DatabaseConnection) -> String {
        let server = connection.linkedServer
        guard connection.type.pluginTypeId != "Cloudflare D1" else {
            return String(format: String(localized: "%1$@: %2$@"), String(localized: "Account ID"), server.host)
        }
        return String(
            format: String(localized: "Host: %@"),
            server.port == 0 ? server.host : "\(server.host):\(server.port)"
        )
    }

    // Behind a tunnel the database host is its far end, usually localhost, so the alert names every server the
    // session crosses. A linked profile is read as it stands now, which is where the connect goes.
    private static func sshDetails(for connection: DatabaseConnection) -> [String] {
        let linked = SSHProfileStorage.shared.refreshingLinkedProfile(connection).resolvedSSHConfig
        let ssh = linked.enabled ? linked : connection.sshConfig
        guard ssh.enabled, !ssh.host.isEmpty else { return [] }

        let port = ssh.port ?? 22
        let target = ssh.username.isEmpty ? "\(ssh.host):\(port)" : "\(ssh.username)@\(ssh.host):\(port)"
        var details = [String(format: String(localized: "SSH Tunnel: %@"), target)]

        let hops = ssh.jumpHosts.filter { !$0.host.isEmpty }
        guard !hops.isEmpty else { return details }

        let described = hops.map { hop -> String in
            let hopPort = hop.port ?? 22
            return hop.username.isEmpty ? "\(hop.host):\(hopPort)" : "\(hop.username)@\(hop.host):\(hopPort)"
        }
        details.append(String(format: String(localized: "Jump Hosts: %@"), described.joined(separator: ", ")))
        return details
    }

    private static func transportDetails(for connection: DatabaseConnection) -> [String] {
        connection.enabledTunnelKinds.compactMap { kind -> String? in
            let target: String
            switch kind {
            case .ssh, .remoteFile, .remoteDatabaseSession:
                return nil
            case .socksProxy:
                guard let proxy = connection.resolvedSOCKSProxyConfig else { return nil }
                target = "\(proxy.host):\(proxy.port)"
            case .tunnelCommand:
                guard let command = connection.resolvedTunnelCommandConfig else { return nil }
                target = command.method.displayName
            case .cloudflare:
                guard let tunnel = connection.resolvedCloudflareConfig else { return nil }
                target = tunnel.accessHostname
            case .cloudSQLProxy:
                guard let proxy = connection.resolvedCloudSQLProxyConfig else { return nil }
                target = proxy.instanceConnectionName
            }
            return String(format: String(localized: "%1$@: %2$@"), kind.displayName, target)
        }
    }
}
