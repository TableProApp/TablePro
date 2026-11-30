//
//  SOCKSProxyManager.swift
//  TablePro
//

import Foundation
import Network
import os

enum SOCKSProxyError: Error, LocalizedError, Equatable {
    case invalidConfiguration
    case unsupportedOnThisSystem
    case listenerFailed(String)
    case connectTimedOut(proxyHost: String, proxyPort: Int)
    case connectFailed(proxyHost: String, proxyPort: Int, underlying: String)

    var errorDescription: String? {
        switch self {
        case .invalidConfiguration:
            return String(localized: "The SOCKS proxy configuration is incomplete. Enter a proxy host and port.")
        case .unsupportedOnThisSystem:
            return String(localized: "SOCKS proxy connections need macOS 14 or later. Use an SSH tunnel instead, or update macOS.")
        case .listenerFailed(let reason):
            return String(format: String(localized: "Could not open a local port for the SOCKS proxy: %@"), reason)
        case .connectTimedOut(let proxyHost, let proxyPort):
            return String(
                format: String(localized: "Timed out connecting through the SOCKS proxy at %@:%@. Check that the proxy is reachable and the credentials are correct."),
                proxyHost, String(proxyPort)
            )
        case .connectFailed(let proxyHost, let proxyPort, let underlying):
            return String(
                format: String(localized: "Could not connect through the SOCKS proxy at %@:%@. %@"),
                proxyHost, String(proxyPort), underlying
            )
        }
    }
}

extension SOCKSProxyError: ConnectionPreflightReporting {
    var failedBeforeDialing: Bool {
        switch self {
        case .invalidConfiguration, .unsupportedOnThisSystem, .listenerFailed:
            return true
        case .connectTimedOut, .connectFailed:
            return false
        }
    }
}

actor SOCKSProxyManager: TunnelForwardOpening {
    static let shared = SOCKSProxyManager()
    private static let logger = Logger(subsystem: "com.TablePro", category: "SOCKSProxyManager")
    private static let networkQueue = DispatchQueue(label: "com.TablePro.SOCKSProxyManager.network")

    private struct RelayPair {
        let inbound: NWConnection
        let outbound: NWConnection
    }

    private struct TunnelState {
        let id: UUID
        let listener: NWListener
        let localPort: Int
        // What every forward of this tunnel dials through: the proxy the connection named, with its credentials.
        let config: SOCKSProxyConfiguration
        let privacyContext: NWParameters.PrivacyContext
        var connectionFailure: ConnectionTimeoutError?
        var relays: [UUID: RelayPair] = [:]
        var addedForwards: [TunnelForwardTarget: AddedForward] = [:]

        /// Shared by every relay pair the listener accepts, so the readout describes the proxy
        /// rather than one of the sockets through it. Held here, which is what makes the totals
        /// vanish with the tunnel the registry only points at weakly.
        let byteCounter = TransportByteCounter()
    }

    private struct AddedForward {
        let listener: NWListener
        let localPort: Int
    }

    // One open per tunnel and target, so drivers redirected together share the forward it opens.
    private struct AddedForwardKey: Hashable {
        let tunnel: UUID
        let target: TunnelForwardTarget
    }

    private var tunnels: [UUID: TunnelState] = [:]
    private var forwardOpens: [AddedForwardKey: Task<Int, any Error>] = [:]
    private var creations = TunnelCreationGenerations()
    private let connectTimeout: TimeInterval
    private let now: @Sendable () -> ContinuousClock.Instant

    init(connectTimeout: TimeInterval = 15, now: @escaping @Sendable () -> ContinuousClock.Instant = { .now }) {
        self.connectTimeout = connectTimeout
        self.now = now
    }

    func createTunnel(
        connectionId: UUID,
        config: SOCKSProxyConfiguration,
        password: String?,
        targetHost: String,
        targetPort: Int
    ) async throws -> Int {
        do {
            return try await createTunnel(
                connectionId: connectionId,
                config: config,
                password: password,
                targetHost: targetHost,
                targetPort: targetPort,
                deadline: ConnectionDeadline(configuredSeconds: Int(connectTimeout.rounded(.up)), startedAt: now())
            )
        } catch is ConnectionTimeoutError {
            throw SOCKSProxyError.connectTimedOut(proxyHost: config.host, proxyPort: config.port)
        }
    }

    func createTunnel(
        connectionId: UUID,
        config: SOCKSProxyConfiguration,
        password: String?,
        targetHost: String,
        targetPort: Int,
        deadline: ConnectionDeadline
    ) async throws -> Int {
        guard config.isValid, Self.nwPort(config.port) != nil, Self.nwPort(targetPort) != nil else {
            throw SOCKSProxyError.invalidConfiguration
        }
        let generation = creations.begin(connectionId)
        defer { creations.finish(generation, for: connectionId) }
        let timeoutEndpoint = ConnectionTimeoutEndpoint.proxy("\(config.host):\(config.port)")
        try deadline.check(endpoint: timeoutEndpoint, at: now())

        if tunnels[connectionId] != nil {
            try await discardTunnel(connectionId: connectionId)
        }

        // `ProxyConfiguration` is macOS 14. Network.framework offers no SOCKS5 path before
        // it, so the connection is refused with a reason rather than failing obscurely.
        guard #available(macOS 14.0, *) else {
            throw SOCKSProxyError.unsupportedOnThisSystem
        }
        let privacyContext = Self.makePrivacyContext(connectionId: connectionId, config: config, password: password)
        try await probeProxyPath(
            config: config,
            privacyContext: privacyContext,
            targetHost: targetHost,
            targetPort: targetPort,
            deadline: deadline,
            timeoutEndpoint: timeoutEndpoint
        )
        try deadline.check(endpoint: timeoutEndpoint, at: now())

        let listener = try makeListener()
        let tunnelId = UUID()
        let relayDeadlines = ConnectionRelayDeadlineProvider(initialDeadline: deadline)
        listener.newConnectionHandler = { [weak self] inbound in
            guard let self else {
                inbound.cancel()
                return
            }
            Task {
                await self.acceptClient(
                    inbound,
                    on: (connectionId, tunnelId),
                    config: config,
                    privacyContext: privacyContext,
                    target: (targetHost, targetPort),
                    relayDeadlines: relayDeadlines
                )
            }
        }
        listener.stateUpdateHandler = { [weak self] state in
            guard case .failed(let error) = state else { return }
            Task { await self?.handleListenerDeath(connectionId: connectionId, listener: listener, error: error) }
        }

        let localPort = try await Self.startListener(
            listener,
            deadline: deadline,
            timeoutEndpoint: timeoutEndpoint,
            now: now
        )
        do {
            try deadline.check(endpoint: timeoutEndpoint, at: now())
        } catch {
            listener.stateUpdateHandler = nil
            listener.cancel()
            throw error
        }
        // A newer createTunnel or a close for this connection came while this one dialed, so it must not adopt.
        guard creations.isNewest(generation, for: connectionId) else {
            listener.stateUpdateHandler = nil
            listener.cancel()
            throw CancellationError()
        }
        let state = TunnelState(
            id: tunnelId,
            listener: listener,
            localPort: localPort,
            config: config,
            privacyContext: privacyContext,
            connectionFailure: nil
        )
        tunnels[connectionId] = state
        TransportActivityRegistry.shared.register(state.byteCounter, for: connectionId)
        Self.logger.info("SOCKS proxy tunnel ready for \(connectionId.uuidString, privacy: .public) on 127.0.0.1:\(localPort)")
        return localPort
    }

    func forwardingTunnel(connectionId: UUID) -> UUID? {
        tunnels[connectionId]?.id
    }

    // Through the proxy and credentials of the tunnel the driver was created on, and it closes with that tunnel. A
    // tunnel rebuilt since then refuses: its settings are not the ones the driver's server was reached through.
    func openForward(
        connectionId: UUID,
        tunnel tunnelId: UUID,
        to target: TunnelForwardTarget,
        deadline: ConnectionDeadline
    ) async throws -> Int {
        guard let state = tunnels[connectionId], state.id == tunnelId else { throw TunnelForwardError.tunnelClosed }
        if let forward = state.addedForwards[target] { return forward.localPort }
        // Network.framework dials a loopback address itself, past the proxy, which would reach this Mac's own ports.
        guard !LocalNetworkAccessDiagnosis.isLoopback(target.host) else { throw TunnelForwardError.invalidTarget }
        let key = AddedForwardKey(tunnel: tunnelId, target: target)
        if let pending = forwardOpens[key] { return try await pending.value }
        let opening = forwardOpens.keys.filter { $0.tunnel == tunnelId }.map(\.target)
        guard Set(state.addedForwards.keys).union(opening).count < TunnelForwardTarget.limitPerTunnel else {
            throw TunnelForwardError.tooManyForwards
        }
        let open = Task {
            try await self.addForward(connectionId: connectionId, on: state, to: target, deadline: deadline)
        }
        forwardOpens[key] = open
        defer { forwardOpens[key] = nil }
        return try await open.value
    }

    private func addForward(
        connectionId: UUID,
        on state: TunnelState,
        to target: TunnelForwardTarget,
        deadline: ConnectionDeadline
    ) async throws -> Int {
        let config = state.config
        let privacyContext = state.privacyContext
        let timeoutEndpoint = ConnectionTimeoutEndpoint.proxy("\(config.host):\(config.port)")
        try await probeProxyPath(
            config: config,
            privacyContext: privacyContext,
            targetHost: target.host,
            targetPort: target.port,
            deadline: deadline,
            timeoutEndpoint: timeoutEndpoint
        )
        try Task.checkCancellation()
        let listener = try makeListener()
        let relayDeadlines = ConnectionRelayDeadlineProvider(initialDeadline: deadline)
        listener.newConnectionHandler = { [weak self] inbound in
            guard let self else {
                inbound.cancel()
                return
            }
            Task {
                await self.acceptClient(
                    inbound,
                    on: (connectionId, state.id),
                    config: config,
                    privacyContext: privacyContext,
                    target: (target.host, target.port),
                    relayDeadlines: relayDeadlines
                )
            }
        }
        listener.stateUpdateHandler = { [weak self] update in
            guard case .failed = update else { return }
            Task { await self?.dropAddedForward(connectionId: connectionId, target: target, listener: listener) }
        }
        // The handlers hold the listener, and nothing else cleans up one this does not adopt.
        let discard = {
            listener.newConnectionHandler = nil
            listener.stateUpdateHandler = nil
            listener.cancel()
        }
        let localPort: Int
        do {
            localPort = try await Self.startListener(listener, deadline: deadline, timeoutEndpoint: timeoutEndpoint, now: now)
        } catch {
            discard()
            throw error
        }
        // The tunnel closed or was replaced while this one dialed.
        guard tunnels[connectionId]?.id == state.id else {
            discard()
            throw TunnelForwardError.tunnelClosed
        }
        tunnels[connectionId]?.addedForwards[target] = AddedForward(listener: listener, localPort: localPort)
        Self.logger.info("SOCKS proxy forward ready for \(connectionId.uuidString, privacy: .public) on 127.0.0.1:\(localPort)")
        return localPort
    }

    private func dropAddedForward(connectionId: UUID, target: TunnelForwardTarget, listener: NWListener) {
        guard tunnels[connectionId]?.addedForwards[target]?.listener === listener else { return }
        tunnels[connectionId]?.addedForwards[target] = nil
        listener.cancel()
    }

    // Also ends a creation still dialing, so nothing it builds is adopted after the close returned.
    func closeTunnel(connectionId: UUID) async throws {
        creations.invalidate(connectionId)
        try await discardTunnel(connectionId: connectionId)
    }

    private func discardTunnel(connectionId: UUID) async throws {
        guard let state = tunnels.removeValue(forKey: connectionId) else { return }
        cancel(state)
    }

    private func cancel(_ state: TunnelState) {
        for (key, open) in forwardOpens where key.tunnel == state.id {
            open.cancel()
        }
        for listener in [state.listener] + state.addedForwards.values.map(\.listener) {
            listener.stateUpdateHandler = nil
            listener.cancel()
        }
        for relay in state.relays.values {
            relay.inbound.cancel()
            relay.outbound.cancel()
        }
    }

    func closeAllTunnels() async {
        creations.invalidateAll()
        let connectionIds = Array(tunnels.keys)
        for connectionId in connectionIds {
            try? await closeTunnel(connectionId: connectionId)
        }
    }

    func hasTunnel(connectionId: UUID) -> Bool {
        tunnels[connectionId] != nil
    }

    func getLocalPort(connectionId: UUID) -> Int? {
        tunnels[connectionId]?.localPort
    }

    func addedForwardPorts(connectionId: UUID) -> [Int] {
        tunnels[connectionId]?.addedForwards.values.map(\.localPort) ?? []
    }

    func consumeLastConnectionFailure(connectionId: UUID) -> ConnectionTimeoutError? {
        guard let failure = tunnels[connectionId]?.connectionFailure else { return nil }
        tunnels[connectionId]?.connectionFailure = nil
        return failure
    }

    private func makeListener() throws -> NWListener {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: .ipv4(.loopback), port: .any)
        parameters.preferNoProxies = true
        do {
            return try NWListener(using: parameters)
        } catch {
            throw SOCKSProxyError.listenerFailed(error.localizedDescription)
        }
    }

    private func probeProxyPath(
        config: SOCKSProxyConfiguration,
        privacyContext: NWParameters.PrivacyContext,
        targetHost: String,
        targetPort: Int,
        deadline: ConnectionDeadline,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws {
        let probe = Self.makeProxiedConnection(privacyContext: privacyContext, targetHost: targetHost, targetPort: targetPort)
        defer { probe.cancel() }
        try await Self.waitUntilReady(
            probe,
            deadline: deadline,
            timeoutEndpoint: timeoutEndpoint,
            proxyHost: config.host,
            proxyPort: config.port,
            now: now
        )
    }

    // A client a replaced tunnel's listener accepted late belongs to that tunnel, whose settings it carries.
    private func acceptClient(
        _ inbound: NWConnection,
        on tunnel: (connectionId: UUID, id: UUID),
        config: SOCKSProxyConfiguration,
        privacyContext: NWParameters.PrivacyContext,
        target: (host: String, port: Int),
        relayDeadlines: ConnectionRelayDeadlineProvider
    ) {
        let connectionId = tunnel.connectionId
        guard let state = tunnels[connectionId], state.id == tunnel.id else {
            inbound.cancel()
            return
        }
        let byteCounter = state.byteCounter

        let relayId = UUID()
        let outbound = Self.makeProxiedConnection(privacyContext: privacyContext, targetHost: target.host, targetPort: target.port)
        let relayBudget = relayDeadlines.next(startedAt: now())
        tunnels[connectionId]?.relays[relayId] = RelayPair(inbound: inbound, outbound: outbound)

        inbound.stateUpdateHandler = { [weak self] state in
            switch state {
            case .failed, .cancelled:
                Task { await self?.removeRelay(connectionId: connectionId, relayId: relayId) }
            default:
                break
            }
        }
        inbound.start(queue: Self.networkQueue)

        Task { [byteCounter, now] in
            do {
                try await Self.waitUntilReady(
                    outbound,
                    deadline: relayBudget.deadline,
                    timeoutEndpoint: .proxy("\(config.host):\(config.port)"),
                    proxyHost: config.host,
                    proxyPort: config.port,
                    now: now
                )
                outbound.stateUpdateHandler = { [weak self] state in
                    switch state {
                    case .failed, .cancelled:
                        Task { await self?.removeRelay(connectionId: connectionId, relayId: relayId) }
                    default:
                        break
                    }
                }
                let finishedDirections = OSAllocatedUnfairLock(initialState: 0)
                let onDirectionFinished: @Sendable () -> Void = { [weak self] in
                    let bothFinished = finishedDirections.withLock { count -> Bool in
                        count += 1
                        return count == 2
                    }
                    guard bothFinished else { return }
                    Task { await self?.removeRelay(connectionId: connectionId, relayId: relayId) }
                }
                Self.pump(inbound, into: outbound, record: byteCounter.recordSent, onFinished: onDirectionFinished)
                Self.pump(outbound, into: inbound, record: byteCounter.recordReceived, onFinished: onDirectionFinished)
            } catch {
                if relayBudget.isInitial, let timeout = error as? ConnectionTimeoutError {
                    await self.recordConnectionFailure(timeout, connectionId: connectionId)
                }
                Self.logger.warning("SOCKS relay setup failed for \(connectionId.uuidString, privacy: .public): \(error.localizedDescription)")
                await self.removeRelay(connectionId: connectionId, relayId: relayId)
            }
        }
    }

    private func recordConnectionFailure(
        _ failure: ConnectionTimeoutError,
        connectionId: UUID
    ) {
        tunnels[connectionId]?.connectionFailure = failure
    }

    private func removeRelay(connectionId: UUID, relayId: UUID) {
        guard let relay = tunnels[connectionId]?.relays.removeValue(forKey: relayId) else { return }
        relay.inbound.cancel()
        relay.outbound.cancel()
    }

    private func handleListenerDeath(connectionId: UUID, listener: NWListener, error: NWError) async {
        guard let state = tunnels[connectionId], state.listener === listener else { return }
        tunnels.removeValue(forKey: connectionId)
        cancel(state)
        Self.logger.warning("SOCKS proxy listener died for \(connectionId.uuidString, privacy: .public): \(error.localizedDescription)")
        await DatabaseManager.shared.handleSOCKSProxyTunnelDied(connectionId: connectionId)
    }

    private static func nwPort(_ port: Int) -> NWEndpoint.Port? {
        UInt16(exactly: port).flatMap { $0 > 0 ? NWEndpoint.Port(rawValue: $0) : nil }
    }

    @available(macOS 14.0, *)
    private static func makePrivacyContext(
        connectionId: UUID,
        config: SOCKSProxyConfiguration,
        password: String?
    ) -> NWParameters.PrivacyContext {
        let proxyEndpoint = NWEndpoint.hostPort(
            host: NWEndpoint.Host(config.host),
            port: nwPort(config.port) ?? 1_080
        )
        var proxy = ProxyConfiguration(socksv5Proxy: proxyEndpoint)
        if !config.username.isEmpty, let password, !password.isEmpty {
            proxy.applyCredential(username: config.username, password: password)
        }
        let context = NWParameters.PrivacyContext(description: "TablePro-SOCKS-\(connectionId.uuidString)")
        context.proxyConfigurations = [proxy]
        return context
    }

    private static func makeProxiedConnection(
        privacyContext: NWParameters.PrivacyContext,
        targetHost: String,
        targetPort: Int
    ) -> NWConnection {
        let parameters = NWParameters.tcp
        parameters.setPrivacyContext(privacyContext)
        return NWConnection(
            host: NWEndpoint.Host(targetHost),
            port: nwPort(targetPort) ?? 1_080,
            using: parameters
        )
    }

    private static func startListener(
        _ listener: NWListener,
        deadline: ConnectionDeadline,
        timeoutEndpoint: ConnectionTimeoutEndpoint,
        now: @Sendable () -> ContinuousClock.Instant
    ) async throws -> Int {
        try deadline.check(endpoint: timeoutEndpoint, at: now())
        let remainingMilliseconds = deadline.remainingMilliseconds(at: now())
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Int, Error>) in
                let resumed = OSAllocatedUnfairLock(initialState: false)
                let existingHandler = listener.stateUpdateHandler
                let finish: @Sendable (Result<Int, Error>) -> Void = { result in
                    let shouldResume = resumed.withLock { done -> Bool in
                        guard !done else { return false }
                        done = true
                        return true
                    }
                    guard shouldResume else { return }
                    listener.stateUpdateHandler = existingHandler
                    continuation.resume(with: result)
                }
                listener.stateUpdateHandler = { state in
                    switch state {
                    case .ready:
                        if let port = listener.port {
                            finish(.success(Int(port.rawValue)))
                        } else {
                            listener.cancel()
                            finish(.failure(SOCKSProxyError.listenerFailed("no port assigned")))
                        }
                    case .failed(let error):
                        listener.cancel()
                        finish(.failure(SOCKSProxyError.listenerFailed(error.localizedDescription)))
                    case .cancelled:
                        finish(.failure(CancellationError()))
                    default:
                        break
                    }
                }
                networkQueue.asyncAfter(deadline: .now() + .milliseconds(remainingMilliseconds)) {
                    let timedOut = resumed.withLock { done -> Bool in
                        guard !done else { return false }
                        done = true
                        return true
                    }
                    guard timedOut else { return }
                    listener.stateUpdateHandler = existingHandler
                    listener.cancel()
                    continuation.resume(throwing: deadline.timeoutError(for: timeoutEndpoint))
                }
                listener.start(queue: networkQueue)
            }
        } onCancel: {
            listener.cancel()
        }
    }

    private static func waitUntilReady(
        _ connection: NWConnection,
        deadline: ConnectionDeadline,
        timeoutEndpoint: ConnectionTimeoutEndpoint,
        proxyHost: String,
        proxyPort: Int,
        now: @Sendable () -> ContinuousClock.Instant
    ) async throws {
        try deadline.check(endpoint: timeoutEndpoint, at: now())
        try await waitUntilReady(
            connection,
            timeoutMilliseconds: deadline.remainingMilliseconds(at: now()),
            timeoutError: deadline.timeoutError(for: timeoutEndpoint),
            proxyHost: proxyHost,
            proxyPort: proxyPort
        )
    }

    private static func waitUntilReady(
        _ connection: NWConnection,
        timeoutMilliseconds: Int,
        timeoutError: any Error,
        proxyHost: String,
        proxyPort: Int
    ) async throws {
        try await withTaskCancellationHandler {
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
                        connection.stateUpdateHandler = nil
                        finish(.success(()))
                    case .failed(let error):
                        connection.cancel()
                        finish(.failure(SOCKSProxyError.connectFailed(
                            proxyHost: proxyHost,
                            proxyPort: proxyPort,
                            underlying: error.localizedDescription
                        )))
                    case .cancelled:
                        finish(.failure(CancellationError()))
                    default:
                        break
                    }
                }
                networkQueue.asyncAfter(deadline: .now() + .milliseconds(timeoutMilliseconds)) {
                    let timedOut = resumed.withLock { done -> Bool in
                        guard !done else { return false }
                        done = true
                        return true
                    }
                    guard timedOut else { return }
                    connection.cancel()
                    continuation.resume(throwing: timeoutError)
                }
                connection.start(queue: networkQueue)
            }
        } onCancel: {
            connection.cancel()
        }
    }

    /// `record` is what makes one call of this recursion a direction: the pair that carries the
    /// client's bytes towards the proxy passes `recordSent`, the pair coming back passes
    /// `recordReceived`. The connection ids are not in scope here, and threading one in would name
    /// the tunnel rather than the direction, which is the half the caller already knows.
    private static func pump(
        _ source: NWConnection,
        into destination: NWConnection,
        record: @escaping @Sendable (Int) -> Void,
        onFinished: @escaping @Sendable () -> Void
    ) {
        source.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { data, _, isComplete, error in
            if let data, !data.isEmpty {
                record(data.count)
                destination.send(content: data, completion: .contentProcessed { sendError in
                    guard sendError == nil else {
                        source.cancel()
                        destination.cancel()
                        onFinished()
                        return
                    }
                    if isComplete {
                        destination.send(content: nil, contentContext: .finalMessage, isComplete: true, completion: .idempotent)
                        onFinished()
                        return
                    }
                    pump(source, into: destination, record: record, onFinished: onFinished)
                })
                return
            }
            if isComplete {
                destination.send(content: nil, contentContext: .finalMessage, isComplete: true, completion: .idempotent)
                onFinished()
                return
            }
            if error != nil {
                source.cancel()
                destination.cancel()
                onFinished()
                return
            }
            pump(source, into: destination, record: record, onFinished: onFinished)
        }
    }
}
