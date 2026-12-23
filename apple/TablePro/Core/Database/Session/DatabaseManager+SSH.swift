//
//  DatabaseManager+SSH.swift
//  TablePro
//
//  Created by Ngo Quoc Dat on 16/12/25.
//

import Foundation

import TableProConnectionLibrary
import TableProSSHConfig
import TableProSSHTransport

// MARK: - SSH Tunnel Helper

extension DatabaseManager {
    // `sshPasswordOverride` is the password Test Connection typed, used instead of the stored one.
    // `ownsAttempt` is asked with nothing suspending before the tunnel is created: tunnels are keyed by
    // connection, and creating one closes whatever a newer attempt opened under the same id.
    // `pinnedSSHRoute` is the route an open session dialed: a linked profile moved since then is refused, not followed.
    // `approvedSSHChain` is what `LocalCredentialConsent.check` approved for a shared row, the only chain it dials.
    internal func buildEffectiveConnection(
        for original: DatabaseConnection,
        sshPasswordOverride: String? = nil,
        approvedSSHChain: ResolvedSSHChain? = nil,
        pinnedSSHRoute: ConnectionDestination.Tunnel? = nil,
        deadline: ConnectionDeadline,
        ownsAttempt: () -> Bool = { true }
    ) async throws -> DatabaseConnection {
        var connection = try routedThroughLinkedProfile(original, pinnedSSHRoute: pinnedSSHRoute)
        // Only the tunnel this connect opens says it secures the transport or names the server behind it; a saved or
        // imported field never does.
        connection.additionalFields[DatabaseConnection.tunnelSecuresTransportKey] = nil
        connection.additionalFields[DatabaseConnection.preTunnelHostKey] = nil
        connection.additionalFields[DatabaseConnection.preTunnelPortKey] = nil
        // Only a remote SQLite session sets these; a stored pair would send every statement to the row's host.
        connection.additionalFields[RemoteSQLiteWire.backendFieldKey] = nil
        connection.additionalFields[RemoteSQLiteWire.tokenFieldKey] = nil
        let enabledKinds = connection.enabledTunnelKinds
        guard enabledKinds.count <= 1 else {
            throw ConnectionTunnelError.mutualExclusivityViolation(enabledKinds)
        }
        if let refusal = ConnectionTunnelError.refusal(for: connection) {
            throw refusal
        }
        if !enabledKinds.isEmpty, !ownsAttempt() {
            throw CancellationError()
        }
        if !enabledKinds.isEmpty {
            // The tunnel built next replaces the one a client may still dial, on another port.
            TerminalSessions.shared.endRelayed(connectionId: connection.id)
        }
        switch enabledKinds.first {
        case .cloudflare:
            return try await buildCloudflareEffectiveConnection(for: connection, deadline: deadline)
        case .cloudSQLProxy:
            return try await buildCloudSQLProxyEffectiveConnection(for: connection, deadline: deadline)
        case .socksProxy:
            return try await buildSOCKSProxyEffectiveConnection(for: connection, deadline: deadline)
        case .tunnelCommand:
            return try await buildTunnelCommandEffectiveConnection(
                for: connection,
                deadline: deadline,
                ownsAttempt: ownsAttempt
            )
        case .remoteFile:
            return try await buildRemoteFileEffectiveConnection(
                for: connection,
                sshPasswordOverride: sshPasswordOverride,
                approvedSSHChain: approvedSSHChain,
                deadline: deadline
            )
        case .remoteDatabaseSession:
            return try await buildRemoteSQLiteEffectiveConnection(
                for: connection,
                sshPasswordOverride: sshPasswordOverride,
                approvedSSHChain: approvedSSHChain,
                deadline: deadline
            )
        case .ssh, .none:
            break
        }

        let sshConfig = connection.resolvedSSHConfig
        // The stored flag alone is not enough: a driver that dials no forwarded port goes around the tunnel.
        guard enabledKinds.first == .ssh, sshConfig.enabled else { return connection }

        if case .disabled = connection.sshTunnelMode { return connection }
        return try await openSSHTunnel(
            for: connection,
            sshPasswordOverride: sshPasswordOverride,
            approvedSSHChain: approvedSSHChain,
            deadline: deadline,
            ownsAttempt: ownsAttempt
        )
    }

    private func openSSHTunnel(
        for connection: DatabaseConnection,
        sshPasswordOverride: String?,
        approvedSSHChain: ResolvedSSHChain?,
        deadline: ConnectionDeadline,
        ownsAttempt: () -> Bool
    ) async throws -> DatabaseConnection {
        let credentials = await sshCredentials(for: connection, passwordOverride: sshPasswordOverride)
        let chain = try await sshChain(for: connection, approved: approvedSSHChain)
        let destination = connection.sshForwardDestination

        guard ownsAttempt() else { throw CancellationError() }
        let tunnelPort = try await SSHTunnelManager.shared.createTunnel(
            connectionId: connection.id,
            chain: chain,
            credentials: credentials,
            destination: destination,
            deadline: deadline
        )
        if let dialed = await SSHTunnelManager.shared.dialedRoute(connectionId: connection.id) {
            connectionStorage.recordDialedSSHRoute(dialed, for: connection.id) {
                SSHProfileStorage.shared.refreshingLinkedProfile($0)
            }
        }

        return tunneledConnection(
            from: connection,
            localPort: tunnelPort,
            forwardsToUnixSocket: destination.isUnixSocket
        )
    }

    // The connection's SSH server alone, for a shell while its database is down. Asks what a connect asks before it signs
    // in, but never runs the pre-connect script, which the user starts by connecting. A question answered with no, or a
    // cancelled sign-in, is a cancel and not a failure.
    internal func openServerShell(for requested: DatabaseConnection) async throws -> LibSSH2Shell {
        let connection = SSHProfileStorage.shared.refreshingLinkedProfile(resolvedConnectionDefinition(for: requested))
        do {
            return try await DialedSecrets.$source.withValue(connection) {
                let approved = try await localCredentialConsent.check(connection, trigger: .request)
                let resolved = try await envVarReferenceConsent.resolve(connection, trigger: .request)
                // A profile that moved while a question was up is refused, never followed.
                let routed = try routedThroughLinkedProfile(resolved, pinnedSSHRoute: connection.destinationTunnel)
                let credentials = await sshCredentials(for: routed, passwordOverride: nil)
                let chain = try await sshChain(for: routed, approved: approved)
                try Task.checkCancellation()
                return try await SSHTunnelManager.shared.openShell(
                    connectionId: routed.id,
                    chain: chain,
                    credentials: credentials,
                    destination: routed.sshForwardDestination,
                    deadline: ConnectionDeadline(configuredSeconds: routed.connectTimeoutSeconds)
                )
            }
        } catch LocalCredentialConsentError.declined, EnvVarReferenceConsentError.declined {
            throw CancellationError()
        } catch let error as SSHTunnelError where error.isUserCancelledAuthentication {
            throw CancellationError()
        }
    }

    // A shared row dials the chain its approval read, and only while its SSH profile still gives the configuration that
    // chain came from. Called after the SSH secrets are read, which suspends: a profile edited meanwhile may have handed
    // over its new secrets, and they must never reach the server nobody approved. Any other row reads `~/.ssh/config`.
    internal func sshChain(
        for connection: DatabaseConnection,
        approved: ResolvedSSHChain?
    ) async throws -> ResolvedSSHChain {
        guard connection.isSharedRow else { return await ResolvedSSHChain.current(connection.resolvedSSHConfig) }
        let current = SSHProfileStorage.shared.refreshingLinkedProfile(connection).resolvedSSHConfig
        guard let approved, approved.config == connection.resolvedSSHConfig, approved.config == current else {
            throw LocalCredentialConsentError.needsPerson
        }
        return approved
    }

    internal func routedThroughLinkedProfile(
        _ connection: DatabaseConnection,
        pinnedSSHRoute: ConnectionDestination.Tunnel?
    ) throws -> DatabaseConnection {
        let routed = SSHProfileStorage.shared.refreshingLinkedProfile(connection)
        if let pinnedSSHRoute, case .profile = routed.sshTunnelMode, routed.destinationTunnel != pinnedSSHRoute {
            throw ConnectionTunnelError.sshProfileMoved
        }
        return routed
    }

    // MARK: - SSH Tunnel Recovery

    func handleSSHTunnelDied(connectionId: UUID) async {
        recoverDeadTunnel(
            connectionId: connectionId,
            kind: "SSH",
            disconnectedMessage: String(localized: "SSH tunnel disconnected.")
        )
    }
}
