//
//  SSHTunnelManager.swift
//  TablePro
//
//  Manages SSH tunnel lifecycle for database connections using libssh2
//

import Foundation
import os

import TableProSSHConfig
import TableProSSHTransport

/// Manages SSH tunnels for database connections using libssh2
actor SSHTunnelManager: TunnelForwardOpening {
    static let shared = SSHTunnelManager()
    private static let logger = Logger(subsystem: "com.TablePro", category: "SSHTunnelManager")

    private var tunnels: [UUID: LibSSH2Tunnel] = [:]
    private var creations = TunnelCreationGenerations()
    // One SSH session per route, shared by every connection on it.
    private let sessions = SSHSessions()
    private let localPortCandidates: @Sendable () -> [Int]
    // One open per tunnel and target, so drivers redirected together share the forward it opens.
    private var forwardOpens: [AddedForwardKey: Task<Int, any Error>] = [:]

    private struct AddedForwardKey: Hashable {
        let tunnel: UUID
        let target: TunnelForwardTarget
    }

    /// Static registry for synchronous termination during app shutdown
    private static let tunnelRegistry = OSAllocatedUnfairLock(initialState: [UUID: LibSSH2Tunnel]())

    init(localPortCandidates: @escaping @Sendable () -> [Int] = { Array(60_000...65_000).shuffled() }) {
        self.localPortCandidates = localPortCandidates
    }

    // Dials `chain` as it was resolved, so what signs in is what the caller read.
    func createTunnel(
        connectionId: UUID,
        chain: ResolvedSSHChain,
        credentials: SSHTunnelCredentials,
        destination: SSHForwardDestination,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) async throws -> Int {
        let generation = creations.begin(connectionId)
        defer { creations.finish(generation, for: connectionId) }
        let timeoutEndpoint = ConnectionTimeoutEndpoint.tunnel("\(chain.config.host):\(chain.config.port ?? 22)")
        try deadline.check(endpoint: timeoutEndpoint)
        if tunnels[connectionId] != nil {
            try await discardTunnel(connectionId: connectionId)
        }

        try deadline.check(endpoint: timeoutEndpoint)
        let tunnel = try await SSHTunnelOpener.open(
            connectionId: connectionId,
            chain: chain,
            credentials: credentials,
            destination: destination,
            sessions: sessions,
            localPortCandidates: localPortCandidates,
            deadline: deadline,
            onDeath: { [weak self] tunnel in
                Task { [weak self] in
                    await self?.handleTunnelDeath(tunnel)
                }
            }
        )

        do {
            try deadline.check(endpoint: timeoutEndpoint)
        } catch {
            tunnel.close()
            throw error
        }
        // A newer createTunnel or a close for this connection came while this one dialed, so it must not adopt.
        guard creations.isNewest(generation, for: connectionId) else {
            tunnel.close()
            throw CancellationError()
        }

        tunnels[connectionId] = tunnel
        Self.tunnelRegistry.withLock { $0[connectionId] = tunnel }
        tunnel.startForwarding(destination: destination)
        // The shared session can die between the destination check and adoption, before this tunnel was listed.
        guard tunnel.isRunning else {
            tunnels.removeValue(forKey: connectionId)
            Self.tunnelRegistry.withLock { $0[connectionId] = nil }
            tunnel.close()
            throw SSHTunnelError.tunnelCreationFailed("The SSH connection closed")
        }

        Self.logger.info("Tunnel created for \(connectionId) on local port \(tunnel.localPort)")
        return tunnel.localPort
    }

    func forwardingTunnel(connectionId: UUID) -> UUID? {
        guard let tunnel = tunnels[connectionId], tunnel.isRunning else { return nil }
        return tunnel.id
    }

    // On the tunnel the driver was created on, so the forward rides the session its chain signed in to, and closes
    // with it. A tunnel rebuilt since then refuses: its chain is not the one the driver's server was reached through.
    func openForward(
        connectionId: UUID,
        tunnel tunnelId: UUID,
        to target: TunnelForwardTarget,
        deadline: ConnectionDeadline
    ) async throws -> Int {
        guard let tunnel = tunnels[connectionId], tunnel.id == tunnelId, tunnel.isRunning else {
            throw TunnelForwardError.tunnelClosed
        }
        let destination = SSHForwardDestination.tcp(host: target.host, port: target.port)
        if let port = tunnel.forwardPort(to: destination) { return port }
        let key = AddedForwardKey(tunnel: tunnelId, target: target)
        if let pending = forwardOpens[key] { return try await pending.value }
        let opening = forwardOpens.keys.filter { $0.tunnel == tunnelId }
            .map { SSHForwardDestination.tcp(host: $0.target.host, port: $0.target.port) }
        guard tunnel.addedDestinations.union(opening).count < TunnelForwardTarget.limitPerTunnel else {
            throw TunnelForwardError.tooManyForwards
        }
        let candidates = localPortCandidates()
        let open = Task {
            try await SSHTunnelOpener.addForward(
                on: tunnel,
                destination: destination,
                localPortCandidates: candidates,
                deadline: deadline
            )
        }
        forwardOpens[key] = open
        defer { forwardOpens[key] = nil }
        return try await open.value
    }

    // Also ends a creation still dialing, so nothing it builds is adopted after the close returned.
    func closeTunnel(connectionId: UUID) async throws {
        creations.invalidate(connectionId)
        try await discardTunnel(connectionId: connectionId)
    }

    private func discardTunnel(connectionId: UUID) async throws {
        guard let tunnel = tunnels.removeValue(forKey: connectionId) else { return }
        Self.tunnelRegistry.withLock { $0[connectionId] = nil }
        cancelForwardOpens(on: tunnel)
        tunnel.close()
    }

    private func cancelForwardOpens(on tunnel: LibSSH2Tunnel) {
        for (key, open) in forwardOpens where key.tunnel == tunnel.id {
            open.cancel()
        }
    }

    func closeAllTunnels() async {
        creations.invalidateAll()
        let currentTunnels = tunnels
        tunnels.removeAll()
        Self.tunnelRegistry.withLock { $0.removeAll(); return }

        for (_, tunnel) in currentTunnels {
            cancelForwardOpens(on: tunnel)
            tunnel.close()
        }
        await sessions.closeAll()
    }

    /// Synchronously terminate all SSH tunnel processes.
    /// Called from `applicationWillTerminate` where async is not available.
    nonisolated func terminateAllProcessesSync() {
        let tunnelsToClose = Self.tunnelRegistry.withLock { dict -> [LibSSH2Tunnel] in
            let tunnels = Array(dict.values)
            dict.removeAll()
            return tunnels
        }
        for tunnel in tunnelsToClose {
            tunnel.closeSync()
        }
        LibSSH2SharedSession.closeAllSync()
    }

    /// Test SSH connectivity without creating a tunnel.
    func testSSHProfile(
        config: SSHConfiguration,
        credentials: SSHTunnelCredentials,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) async throws {
        let testTask = Task.detached {
            try await LibSSH2TunnelFactory.testConnection(
                config: config,
                credentials: credentials,
                deadline: deadline
            )
        }
        try await withTaskCancellationHandler {
            try await testTask.value
        } onCancel: {
            testTask.cancel()
        }
    }

    /// Check if a tunnel exists for a connection
    func hasTunnel(connectionId: UUID) -> Bool {
        guard let tunnel = tunnels[connectionId] else { return false }
        return tunnel.isRunning
    }

    /// Get the local port for an existing tunnel
    func dialedRoute(connectionId: UUID) -> DialedSSHRoute? {
        tunnels[connectionId]?.dialedRoute
    }

    // user@host of the server the connection's tunnel ends at, nil when none is up. No I/O and no hop to the actor, so
    // a menu can ask.
    nonisolated static func shellDestination(connectionId: UUID) -> String? {
        guard let tunnel = tunnelRegistry.withLock({ $0[connectionId] }), tunnel.isRunning else { return nil }
        return tunnel.shellDestination
    }

    // On the session the tunnel signed in with: nothing signs in again and no host key is asked about.
    func makeShell(connectionId: UUID) throws -> LibSSH2Shell {
        guard let shell = tunnels[connectionId]?.makeShell() else { throw SSHShellError.noTunnel }
        return shell
    }

    // For a connection whose database is down: signs in as its tunnel would, or takes the session it still has.
    func openShell(
        connectionId: UUID,
        chain: ResolvedSSHChain,
        credentials: SSHTunnelCredentials,
        destination: SSHForwardDestination,
        deadline: ConnectionDeadline
    ) async throws -> LibSSH2Shell {
        try await SSHTunnelOpener.openShell(
            connectionId: connectionId,
            chain: chain,
            credentials: credentials,
            destination: destination,
            sessions: sessions,
            deadline: deadline
        )
    }

    func getLocalPort(connectionId: UUID) -> Int? {
        guard let tunnel = tunnels[connectionId], tunnel.isRunning else {
            return nil
        }
        return tunnel.localPort
    }

    /// The reason this tunnel last failed to open a forwarding channel, cleared as it is read.
    /// The connect path reports it in place of the database driver's error, which can only ever
    /// name a timeout because the driver sees an accepted socket that stayed silent.
    func consumeLastForwardFailure(connectionId: UUID) -> (any Error)? {
        tunnels[connectionId]?.consumeLastForwardFailure()
    }

    // MARK: - Private

    // Only the tunnel listed for its connection: one already replaced or closed has nothing to recover.
    private func handleTunnelDeath(_ tunnel: LibSSH2Tunnel) async {
        let connectionId = tunnel.connectionId
        guard tunnels[connectionId] === tunnel else { return }
        tunnels.removeValue(forKey: connectionId)
        Self.tunnelRegistry.withLock { $0[connectionId] = nil }
        cancelForwardOpens(on: tunnel)
        Self.logger.warning("Tunnel died for connection \(connectionId)")
        await DatabaseManager.shared.handleSSHTunnelDied(connectionId: connectionId)
    }
}
