//
//  TunnelForwardingTests.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProPluginKit
import TableProSSHConfig
import Testing

private actor RecordingForwards: TunnelForwardOpening {
    private(set) var requests: [(connectionId: UUID, tunnel: UUID, target: TunnelForwardTarget)] = []
    let port: Int

    init(port: Int) {
        self.port = port
    }

    func forwardingTunnel(connectionId: UUID) -> UUID? { nil }

    func openForward(
        connectionId: UUID,
        tunnel: UUID,
        to target: TunnelForwardTarget,
        deadline: ConnectionDeadline
    ) async throws -> Int {
        requests.append((connectionId, tunnel, target))
        return port
    }

    func closeTunnel(connectionId: UUID) async throws {}

    func hasTunnel(connectionId: UUID) async -> Bool { true }
}

@MainActor
struct TunnelForwardingTests {
    @Test("Only an SSH tunnel and a SOCKS proxy open forwards; every other transport carries one address")
    func onlySSHAndSOCKSOpenForwards() {
        var ssh = DatabaseConnection(name: "SSH", type: .oracle)
        ssh.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "ssh.example.com"))
        var socks = DatabaseConnection(name: "SOCKS", type: .oracle)
        socks.socksProxyMode = .inline(SOCKSProxyConfiguration(host: "proxy.example.com"))
        var cloudflare = DatabaseConnection(name: "Cloudflare", type: .oracle)
        cloudflare.cloudflareTunnelMode = .inline(CloudflareConfiguration(accessHostname: "db.example.com"))
        var command = DatabaseConnection(name: "Command", type: .oracle)
        command.tunnelCommandMode = .inline(TunnelCommandConfiguration(method: .kubectl, kubernetesResource: "service/db"))
        let direct = DatabaseConnection(name: "Direct", host: "scan.example.com", port: 1_521, type: .oracle)

        #expect(DatabaseManager.shared.tunnelForwards(for: ssh) is SSHTunnelManager)
        #expect(DatabaseManager.shared.tunnelForwards(for: socks) is SOCKSProxyManager)
        #expect(DatabaseManager.shared.tunnelForwards(for: cloudflare) == nil)
        #expect(DatabaseManager.shared.tunnelForwards(for: command) == nil)
        #expect(DatabaseManager.shared.tunnelForwards(for: direct) == nil)
    }

    @Test("The driver's forward is asked of the connection's own tunnel and dialed on this Mac")
    func forwardOpenerAsksTheConnectionsTunnel() async throws {
        let forwards = RecordingForwards(port: 61_234)
        let connectionId = UUID()
        let tunnel = UUID()
        let open = DatabaseDriverFactory.forwardOpener(
            forwards, connectionId: connectionId, tunnel: tunnel, connectTimeoutSeconds: 10
        )

        let endpoint = try await open(" node2.example.com ", 1_531)

        #expect(endpoint == PluginForwardedEndpoint(host: "127.0.0.1", port: 61_234))
        let expected = try TunnelForwardTarget(host: "node2.example.com", port: 1_531)
        let requests = await forwards.requests
        #expect(requests.count == 1)
        #expect(requests.first?.connectionId == connectionId)
        #expect(requests.first?.tunnel == tunnel)
        #expect(requests.first?.target == expected)
    }

    @Test("An address no tunnel could forward to is refused before the tunnel is asked")
    func unusableTargetIsRefusedFirst() async {
        let forwards = RecordingForwards(port: 61_234)
        let open = DatabaseDriverFactory.forwardOpener(
            forwards, connectionId: UUID(), tunnel: UUID(), connectTimeoutSeconds: 10
        )

        for (host, port) in [("", 1_521), ("node2", 0), ("node2", 65_536), ("node 2", 1_521), ("node2\r\nEVIL", 1_521)] {
            await #expect(throws: TunnelForwardError.invalidTarget) {
                _ = try await open(host, port)
            }
        }
        #expect(await forwards.requests.isEmpty)
    }

    @Test("An SSH forward needs the connection's own tunnel, and nothing binds or dials without one")
    func sshForwardNeedsTheTunnel() async throws {
        let portsAsked = OSAllocatedUnfairLock(initialState: 0)
        let manager = SSHTunnelManager(localPortCandidates: {
            portsAsked.withLock { $0 += 1 }
            return [60_000]
        })

        await #expect(throws: TunnelForwardError.tunnelClosed) {
            _ = try await manager.openForward(
                connectionId: UUID(),
                tunnel: UUID(),
                to: TunnelForwardTarget(host: "node2.example.com", port: 1_531),
                deadline: ConnectionDeadline(configuredSeconds: 5)
            )
        }
        #expect(portsAsked.withLock { $0 } == 0)
    }
}
