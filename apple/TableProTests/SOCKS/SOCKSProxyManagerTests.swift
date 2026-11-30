import Foundation
import Network
import os
import Testing

@testable import TablePro
import TableProTestSupport

struct SOCKSProxyManagerTests {
    private func config(port: Int, username: String = "") -> SOCKSProxyConfiguration {
        SOCKSProxyConfiguration(host: "127.0.0.1", port: port, username: username)
    }

    private func expectPortEventuallyFree(_ port: Int, host: String = "127.0.0.1") async throws {
        try await waitUntil { await !LoopbackPort.isReachable(host: host, port: port) }
    }

    @Test("invalid configuration is rejected without touching the network")
    func invalidConfiguration() async {
        let manager = SOCKSProxyManager(connectTimeout: 1)
        await #expect(throws: SOCKSProxyError.invalidConfiguration) {
            _ = try await manager.createTunnel(
                connectionId: UUID(),
                config: SOCKSProxyConfiguration(host: "", port: 1_080),
                password: nil,
                targetHost: "db.example.com",
                targetPort: 5_432
            )
        }
        await #expect(throws: SOCKSProxyError.invalidConfiguration) {
            _ = try await manager.createTunnel(
                connectionId: UUID(),
                config: SOCKSProxyConfiguration(host: "127.0.0.1", port: 0),
                password: nil,
                targetHost: "db.example.com",
                targetPort: 5_432
            )
        }
        await #expect(throws: SOCKSProxyError.invalidConfiguration) {
            _ = try await manager.createTunnel(
                connectionId: UUID(),
                config: SOCKSProxyConfiguration(host: "127.0.0.1", port: 1_080),
                password: nil,
                targetHost: "db.example.com",
                targetPort: 70_000
            )
        }
    }

    @Test("bytes round-trip through the proxy to the target")
    func byteRoundTrip() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        let localPort = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "db.internal.example",
            targetPort: 5_432
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }

        let client = try await TestTCPClient.connect(port: localPort)
        defer { client.cancel() }
        let payload = Data("SELECT 1".utf8)
        try await client.send(payload)
        let echoed = try await client.receive(count: payload.count)
        #expect(echoed == payload)
        #expect(await manager.hasTunnel(connectionId: connectionId))
    }

    @Test("the target hostname reaches the proxy unresolved")
    func remoteDNS() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "only-resolves-behind-the-bastion.internal",
            targetPort: 3_306
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }

        let request = try #require(server.capturedConnectRequest)
        #expect(request.addressType == 0x03)
        #expect(request.address == Data("only-resolves-behind-the-bastion.internal".utf8))
        #expect(request.port == 3_306)
    }

    @Test("username and password are negotiated per RFC 1929")
    func credentialNegotiation() async throws {
        let server = FakeSOCKS5Server(behavior: .echo, username: "tester", password: "s3cret")
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port, username: "tester"),
            password: "s3cret",
            targetHost: "db.internal.example",
            targetPort: 5_432
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }

        #expect(server.sawAuthNegotiation)
    }

    @Test("rejected credentials fail tunnel creation")
    func rejectedCredentials() async throws {
        let server = FakeSOCKS5Server(behavior: .rejectAuth, username: "tester", password: "expected")
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 2)
        let connectionId = UUID()
        await #expect(throws: SOCKSProxyError.self) {
            _ = try await manager.createTunnel(
                connectionId: connectionId,
                config: config(port: server.port, username: "tester"),
                password: "wrong",
                targetHost: "db.internal.example",
                targetPort: 5_432
            )
        }
        #expect(await !manager.hasTunnel(connectionId: connectionId))
    }

    @Test("an unreachable proxy times out within the deadline")
    func proxyUnreachable() async throws {
        let freePort = try #require(LoopbackPort.allocateFree())
        let manager = SOCKSProxyManager(connectTimeout: 1)
        let started = Date()
        let creation = Task {
            try await manager.createTunnel(
                connectionId: UUID(),
                config: config(port: freePort),
                password: nil,
                targetHost: "db.internal.example",
                targetPort: 5_432
            )
        }
        defer { creation.cancel() }

        let result = try #require(await BoundedCall.result(within: .seconds(2)) {
            await creation.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected an unreachable SOCKS proxy to fail")
            return
        }
        #expect(error is SOCKSProxyError)
        #expect(Date().timeIntervalSince(started) < 10)
    }

    @Test("a silent proxy times out within the deadline")
    func silentProxyTimesOut() async throws {
        let server = FakeSOCKS5Server(behavior: .neverReply)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 30)
        let creation = Task {
            let deadline = ConnectionDeadline(
                configuredSeconds: 30,
                instant: ContinuousClock.now.advanced(by: .milliseconds(500))
            )
            try await manager.createTunnel(
                connectionId: UUID(),
                config: config(port: server.port),
                password: nil,
                targetHost: "db.internal.example",
                targetPort: 5_432,
                deadline: deadline
            )
        }
        defer { creation.cancel() }
        try await waitUntil { server.acceptedConnectionCount > 0 }

        let result = try #require(await BoundedCall.result(within: .seconds(2)) {
            await creation.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected the silent SOCKS proxy to reach the connection deadline")
            return
        }
        #expect((error as? ConnectionTimeoutError) == ConnectionTimeoutError(
            endpoint: .proxy("127.0.0.1:\(server.port)"),
            configuredSeconds: 30
        ))
    }

    @Test("cancelling tunnel creation returns promptly")
    func cancellationDuringCreate() async throws {
        let server = FakeSOCKS5Server(behavior: .neverReply)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 30)
        let connectionId = UUID()
        let creation = Task {
            try await manager.createTunnel(
                connectionId: connectionId,
                config: config(port: server.port),
                password: nil,
                targetHost: "db.internal.example",
                targetPort: 5_432
            )
        }
        defer { creation.cancel() }
        try await waitUntil { server.acceptedConnectionCount > 0 }
        let started = Date()
        creation.cancel()
        let result = try #require(await BoundedCall.result(within: .seconds(2)) {
            await creation.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected cancellation to stop SOCKS tunnel creation")
            return
        }
        #expect(error is CancellationError)
        #expect(Date().timeIntervalSince(started) < 5)
        #expect(await !manager.hasTunnel(connectionId: connectionId))
    }

    @Test("the first relay keeps the tunnel creation deadline")
    func firstRelayUsesCreationDeadline() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let skew = OSAllocatedUnfairLock(initialState: Duration.zero)
        let manager = SOCKSProxyManager(connectTimeout: 30, now: { .now.advanced(by: skew.withLock { $0 }) })
        let connectionId = UUID()
        let deadline = ConnectionDeadline(
            configuredSeconds: 30,
            instant: ContinuousClock.now.advanced(by: .seconds(10))
        )
        let localPort = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "db.internal.example",
            targetPort: 5_432,
            deadline: deadline
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }

        skew.withLock { $0 = .seconds(11) }
        let client = try await TestTCPClient.connect(port: localPort)
        defer { client.cancel() }

        var failure: ConnectionTimeoutError?
        try await waitUntil {
            failure = await manager.consumeLastConnectionFailure(connectionId: connectionId)
            return failure != nil
        }
        #expect(failure == ConnectionTimeoutError(
            endpoint: .proxy("127.0.0.1:\(server.port)"),
            configuredSeconds: 30
        ))
    }

    @Test("two concurrent clients relay independently through one tunnel")
    func concurrentClients() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        let localPort = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "db.internal.example",
            targetPort: 5_432
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }

        async let first: Data = {
            let client = try await TestTCPClient.connect(port: localPort)
            defer { client.cancel() }
            try await client.send(Data("first-payload".utf8))
            return try await client.receive(count: "first-payload".utf8.count)
        }()
        async let second: Data = {
            let client = try await TestTCPClient.connect(port: localPort)
            defer { client.cancel() }
            try await client.send(Data("second".utf8))
            return try await client.receive(count: "second".utf8.count)
        }()

        let results = try await (first, second)
        #expect(results.0 == Data("first-payload".utf8))
        #expect(results.1 == Data("second".utf8))
        #expect(await manager.hasTunnel(connectionId: connectionId))
    }

    @Test("closing the tunnel frees the local port")
    func closeTunnelFreesPort() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        let localPort = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "db.internal.example",
            targetPort: 5_432
        )
        #expect(await manager.hasTunnel(connectionId: connectionId))
        #expect(await manager.getLocalPort(connectionId: connectionId) == localPort)

        try await manager.closeTunnel(connectionId: connectionId)
        #expect(await !manager.hasTunnel(connectionId: connectionId))
        #expect(await manager.getLocalPort(connectionId: connectionId) == nil)
        try await expectPortEventuallyFree(localPort)
    }

    @Test("recreating a tunnel for the same connection replaces the old one")
    func recreateReplacesExisting() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        let firstPort = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "db.internal.example",
            targetPort: 5_432
        )
        let secondPort = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "db.internal.example",
            targetPort: 5_432
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }

        #expect(await manager.getLocalPort(connectionId: connectionId) == secondPort)
        try await expectPortEventuallyFree(firstPort)
    }

    private func forwardTarget(_ host: String, _ port: Int) throws -> TunnelForwardTarget {
        try TunnelForwardTarget(host: host, port: port)
    }

    @Test("a forward to another address goes through the tunnel's own proxy and credentials, unresolved")
    func addedForwardRidesTheTunnelsProxy() async throws {
        let server = FakeSOCKS5Server(behavior: .echo, username: "tester", password: "s3cret")
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        let firstPort = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port, username: "tester"),
            password: "s3cret",
            targetHost: "scan.internal.example",
            targetPort: 1_521
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }

        let tunnel = try #require(await manager.forwardingTunnel(connectionId: connectionId))
        let forwardPort = try await manager.openForward(
            connectionId: connectionId,
            tunnel: tunnel,
            to: forwardTarget("node2.internal.example", 1_531),
            deadline: ConnectionDeadline(configuredSeconds: 5)
        )

        #expect(forwardPort != firstPort)
        let client = try await TestTCPClient.connect(port: forwardPort)
        defer { client.cancel() }
        try await client.send(Data("CONNECT".utf8))
        #expect(try await client.receive(count: 7) == Data("CONNECT".utf8))
        let request = try #require(server.capturedConnectRequest)
        #expect(request.addressType == 0x03)
        #expect(request.address == Data("node2.internal.example".utf8))
        #expect(request.port == 1_531)
        #expect(server.sawAuthNegotiation)
    }

    @Test("drivers redirected to the same address share one forward")
    func addedForwardIsShared() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "scan.internal.example",
            targetPort: 1_521
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }
        let target = try forwardTarget("node2.internal.example", 1_531)
        let deadline = ConnectionDeadline(configuredSeconds: 5)
        let tunnel = try #require(await manager.forwardingTunnel(connectionId: connectionId))

        async let first = manager.openForward(connectionId: connectionId, tunnel: tunnel, to: target, deadline: deadline)
        async let second = manager.openForward(connectionId: connectionId, tunnel: tunnel, to: target, deadline: deadline)
        let ports = try await (first, second)
        let third = try await manager.openForward(connectionId: connectionId, tunnel: tunnel, to: target, deadline: deadline)

        #expect(ports.0 == ports.1)
        #expect(third == ports.0)
        #expect(await manager.addedForwardPorts(connectionId: connectionId) == [third])
    }

    @Test("a forward opens only on the connection's own tunnel, and reaches nothing without one")
    func addedForwardNeedsTheTunnel() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }
        let manager = SOCKSProxyManager(connectTimeout: 5)

        await #expect(throws: TunnelForwardError.tunnelClosed) {
            _ = try await manager.openForward(
                connectionId: UUID(),
                tunnel: UUID(),
                to: forwardTarget("node2.internal.example", 1_531),
                deadline: ConnectionDeadline(configuredSeconds: 5)
            )
        }
        #expect(server.acceptedConnectionCount == 0)
    }

    @Test("an address on this Mac is refused, since Network.framework would dial it past the proxy")
    func addedForwardRefusesLoopback() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "scan.internal.example",
            targetPort: 1_521
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }
        let accepted = server.acceptedConnectionCount
        let tunnel = try #require(await manager.forwardingTunnel(connectionId: connectionId))

        for host in ["127.0.0.1", "localhost", "::1"] {
            await #expect(throws: TunnelForwardError.invalidTarget) {
                _ = try await manager.openForward(
                    connectionId: connectionId,
                    tunnel: tunnel,
                    to: forwardTarget(host, 1_531),
                    deadline: ConnectionDeadline(configuredSeconds: 5)
                )
            }
        }
        #expect(server.acceptedConnectionCount == accepted)
    }

    @Test("closing the tunnel closes its forwards")
    func closingTheTunnelClosesItsForwards() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "scan.internal.example",
            targetPort: 1_521
        )
        let tunnel = try #require(await manager.forwardingTunnel(connectionId: connectionId))
        let forwardPort = try await manager.openForward(
            connectionId: connectionId,
            tunnel: tunnel,
            to: forwardTarget("node2.internal.example", 1_531),
            deadline: ConnectionDeadline(configuredSeconds: 5)
        )

        try await manager.closeTunnel(connectionId: connectionId)

        #expect(await manager.addedForwardPorts(connectionId: connectionId).isEmpty)
        try await expectPortEventuallyFree(forwardPort)
    }

    @Test("a driver created on a tunnel since replaced opens nothing through the new one")
    func addedForwardStaysOnItsOwnTunnel() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "scan.internal.example",
            targetPort: 1_521
        )
        let replaced = try #require(await manager.forwardingTunnel(connectionId: connectionId))
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "scan.internal.example",
            targetPort: 1_521
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }
        let accepted = server.acceptedConnectionCount

        await #expect(throws: TunnelForwardError.tunnelClosed) {
            _ = try await manager.openForward(
                connectionId: connectionId,
                tunnel: replaced,
                to: forwardTarget("node2.internal.example", 1_531),
                deadline: ConnectionDeadline(configuredSeconds: 5)
            )
        }
        #expect(server.acceptedConnectionCount == accepted)
        #expect(await manager.forwardingTunnel(connectionId: connectionId) != replaced)
    }

    @Test("a tunnel opens a bounded number of forwards")
    func addedForwardsAreBounded() async throws {
        let server = FakeSOCKS5Server(behavior: .echo)
        try await server.start()
        defer { server.stop() }

        let manager = SOCKSProxyManager(connectTimeout: 5)
        let connectionId = UUID()
        _ = try await manager.createTunnel(
            connectionId: connectionId,
            config: config(port: server.port),
            password: nil,
            targetHost: "scan.internal.example",
            targetPort: 1_521
        )
        defer { Task { try await manager.closeTunnel(connectionId: connectionId) } }
        let deadline = ConnectionDeadline(configuredSeconds: 5)
        let tunnel = try #require(await manager.forwardingTunnel(connectionId: connectionId))
        for node in 1...TunnelForwardTarget.limitPerTunnel {
            _ = try await manager.openForward(
                connectionId: connectionId,
                tunnel: tunnel,
                to: forwardTarget("node\(node).internal.example", 1_521),
                deadline: deadline
            )
        }

        await #expect(throws: TunnelForwardError.tooManyForwards) {
            _ = try await manager.openForward(
                connectionId: connectionId,
                tunnel: tunnel,
                to: forwardTarget("one-more.internal.example", 1_521),
                deadline: deadline
            )
        }
    }
}

private struct TestTCPClient {
    let connection: NWConnection

    static func connect(port: Int) async throws -> TestTCPClient {
        guard let nwPort = NWEndpoint.Port(rawValue: UInt16(port)) else { throw POSIXError(.EINVAL) }
        let connection = NWConnection(host: "127.0.0.1", port: nwPort, using: .tcp)
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            let resumed = OSAllocatedUnfairLock(initialState: false)
            let finish: @Sendable (Result<Void, Error>) -> Void = { result in
                let shouldResume = resumed.withLock { done -> Bool in
                    guard !done else { return false }
                    done = true
                    return true
                }
                guard shouldResume else { return }
                continuation.resume(with: result)
            }
            connection.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    finish(.success(()))
                case .failed(let error):
                    finish(.failure(error))
                case .cancelled:
                    finish(.failure(CancellationError()))
                default:
                    break
                }
            }
            connection.start(queue: .global(qos: .userInitiated))
        }
        return TestTCPClient(connection: connection)
    }

    func send(_ data: Data) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            connection.send(content: data, completion: .contentProcessed { error in
                if let error {
                    continuation.resume(throwing: error)
                } else {
                    continuation.resume()
                }
            })
        }
    }

    func receive(count: Int) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            connection.receive(minimumIncompleteLength: count, maximumLength: count) { data, _, _, error in
                if let data, data.count == count {
                    continuation.resume(returning: data)
                } else {
                    continuation.resume(throwing: error ?? NWError.posix(.ECONNRESET))
                }
            }
        }
    }

    func cancel() {
        connection.cancel()
    }
}
