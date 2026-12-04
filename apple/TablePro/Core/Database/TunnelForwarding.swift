//
//  TunnelForwarding.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// A tunnel that carries more than its first forward: another address, through the SSH session or SOCKS proxy the
// connection already approved and opened. Nothing here signs in, resolves a route or reads a setting again.
protocol TunnelForwardOpening: TunnelManaging {
    // The tunnel a driver created now opens its forwards on, nil when the connection has none open.
    func forwardingTunnel(connectionId: UUID) async -> UUID?

    func openForward(
        connectionId: UUID,
        tunnel: UUID,
        to target: TunnelForwardTarget,
        deadline: ConnectionDeadline
    ) async throws -> Int
}

struct TunnelForwardTarget: Hashable, Sendable {
    // A listener names its cluster's nodes and dispatchers; past this, one naming a new address on every connect would
    // keep opening listening ports for as long as the tunnel lives.
    static let limitPerTunnel = 16

    let host: String
    let port: Int

    init(host: String, port: Int) throws(TunnelForwardError) {
        let trimmed = host.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, trimmed.utf8.count <= 255,
              !trimmed.unicodeScalars.contains(where: { $0.properties.isWhitespace || $0.value < 0x20 || $0.value == 0x7F }),
              (1...65_535).contains(port)
        else { throw TunnelForwardError.invalidTarget }
        self.host = trimmed
        self.port = port
    }
}

enum TunnelForwardError: Error, LocalizedError, Equatable {
    case tunnelClosed
    case invalidTarget
    case tooManyForwards

    var errorDescription: String? {
        switch self {
        case .tunnelClosed:
            return String(localized: "The connection's tunnel is closed.")
        case .invalidTarget:
            return String(localized: "The server named an address the tunnel cannot forward to.")
        case .tooManyForwards:
            return String(
                format: String(localized: "The tunnel already forwards to %d other addresses for this connection."),
                TunnelForwardTarget.limitPerTunnel
            )
        }
    }
}

extension DatabaseManager {
    // The kinds whose transport reaches more than one address. A Cloud SQL Auth Proxy, a Cloudflare tunnel and a tunnel
    // command each carry the one address they were started for.
    func tunnelForwards(for connection: DatabaseConnection) -> (any TunnelForwardOpening)? {
        switch connection.activeTunnelKind {
        case .ssh: return SSHTunnelManager.shared
        case .socksProxy: return SOCKSProxyManager.shared
        case .cloudflare, .cloudSQLProxy, .tunnelCommand, .remoteFile, .remoteDatabaseSession, .none: return nil
        }
    }
}

extension DatabaseDriverFactory {
    // Each call gets the connect timeout of its own, since a driver asks again when it redials.
    static func forwardOpener(
        _ forwards: any TunnelForwardOpening,
        connectionId: UUID,
        tunnel: UUID,
        connectTimeoutSeconds: Int?
    ) -> @Sendable (_ host: String, _ port: Int) async throws -> PluginForwardedEndpoint {
        { host, port in
            let target = try TunnelForwardTarget(host: host, port: port)
            let deadline = ConnectionDeadline(configuredSeconds: connectTimeoutSeconds)
            let localPort = try await forwards.openForward(
                connectionId: connectionId,
                tunnel: tunnel,
                to: target,
                deadline: deadline
            )
            return PluginForwardedEndpoint(host: "127.0.0.1", port: localPort)
        }
    }
}
