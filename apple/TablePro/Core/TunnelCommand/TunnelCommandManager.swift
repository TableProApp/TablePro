//
//  TunnelCommandManager.swift
//  TablePro
//

import Darwin
import Foundation
import os
import TableProProcess

// Watches the forward it started, so its death becomes a reconnect rather than a session that quietly stops working.
actor TunnelCommandManager: TunnelManaging {
    static let shared = TunnelCommandManager()
    private static let logger = Logger(subsystem: "com.TablePro", category: "TunnelCommandManager")

    private static let readinessPollInterval: UInt64 = 250_000_000
    private static let portRetryCount = 5
    private static let stalePidsDefaultsKey = "tunnelCommandStalePids"

    private struct TunnelState {
        let runner: any SupervisedProcessRunner
        let localPort: Int
    }

    private var tunnels: [UUID: TunnelState] = [:]
    private var creations = TunnelCreationGenerations()
    private var pidRecords: [UUID: TunnelCommandPidRecord] = [:]
    private let runnerFactory: () -> any SupervisedProcessRunner
    private let tools: any ToolEnvironmentProviding
    private let targetResolver: SSMTargetResolving
    private var staleSweep: Task<Void, Never>?
    private let reaperTimings: StaleProcessReaper.Timings

    private static let runnerRegistry = OSAllocatedUnfairLock(initialState: [UUID: any SupervisedProcessRunner]())

    init(
        runnerFactory: @escaping () -> any SupervisedProcessRunner = { ProcessSupervisedRunner() },
        tools: any ToolEnvironmentProviding = ShellEnvironmentService.shared,
        targetResolver: @escaping SSMTargetResolving = {
            try await SSMTargetResolver().resolve($0, deadline: $1, timeoutEndpoint: $2)
        },
        reaperTimings: StaleProcessReaper.Timings = .production
    ) {
        self.runnerFactory = runnerFactory
        self.tools = tools
        self.targetResolver = targetResolver
        self.reaperTimings = reaperTimings
    }

    func createTunnel(
        connectionId: UUID,
        config: TunnelCommandConfiguration,
        remoteHost: String,
        remotePort: Int,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) async throws -> Int {
        let generation = creations.begin(connectionId)
        defer { creations.finish(generation, for: connectionId) }
        let timeoutEndpoint = ConnectionTimeoutEndpoint.tunnel("\(remoteHost):\(remotePort)")
        try deadline.check(endpoint: timeoutEndpoint)
        await sweepStalePidsIfNeeded()
        try deadline.check(endpoint: timeoutEndpoint)

        if tunnels[connectionId] != nil {
            try await discardTunnel(connectionId: connectionId)
        }

        // Once per start, not per port: a replaced instance is found on the next start, a reconnect included.
        let launched = try await resolvingTagTarget(
            of: config,
            for: connectionId,
            generation: generation,
            deadline: deadline,
            timeoutEndpoint: timeoutEndpoint
        )
        try deadline.check(endpoint: timeoutEndpoint)
        // A newer createTunnel or a close for this connection came during the lookup.
        guard creations.isNewest(generation, for: connectionId) else { throw CancellationError() }
        var lastError: Error = TunnelCommandError.noAvailablePort

        for _ in 0..<Self.portRetryCount {
            try deadline.check(endpoint: timeoutEndpoint)
            guard let port = LoopbackPort.allocateFree() else {
                throw TunnelCommandError.noAvailablePort
            }
            let invocation = try TunnelCommandBuilder.invocation(
                for: launched,
                localPort: port,
                remoteHost: remoteHost,
                remotePort: remotePort
            )
            let binaryPath = try await resolveExecutablePath(invocation.executable)
            let environment = await childEnvironment()
            // The lookup and the environment can wait on the login shell; a close or a newer start may have come meanwhile.
            try deadline.check(endpoint: timeoutEndpoint)
            try Task.checkCancellation()
            guard creations.isNewest(generation, for: connectionId) else { throw CancellationError() }
            let executable = URL(fileURLWithPath: binaryPath)
            let arguments = invocation.arguments
            let command = launched.method == .custom
                ? ProcessCommand.userAuthored(executable: executable, arguments: arguments, environment: environment)
                : ProcessCommand(executable: executable, arguments: arguments, environment: environment)
            let runner = runnerFactory()

            do {
                try runner.start(command)
            } catch let refusal as ProcessLaunchError {
                throw refusal
            } catch {
                throw TunnelCommandError.executableNotFound(invocation.executable)
            }

            // Every exit from here stops the process, cancellation included. A connect the user
            // cancels while the port is still being waited on would otherwise leave the forward
            // running until the next launch swept it, still holding its port.
            do {
                try await awaitReadiness(
                    runner: runner,
                    port: port,
                    deadline: deadline,
                    timeoutEndpoint: timeoutEndpoint
                )
                try deadline.check(endpoint: timeoutEndpoint)
            } catch {
                runner.stop()
                if let commandError = error as? TunnelCommandError,
                   case .startupFailed(let tail) = commandError,
                   Self.isPortInUse(tail) {
                    Self.logger.notice("Tunnel command port \(port) in use, retrying with another")
                    lastError = TunnelCommandError.noAvailablePort
                    continue
                }
                throw error
            }

            // A newer createTunnel or a close for this connection came while this one dialed, so it must not adopt.
            guard creations.isNewest(generation, for: connectionId) else {
                runner.stop()
                throw CancellationError()
            }
            register(
                connectionId: connectionId,
                runner: runner,
                port: port,
                binaryPath: binaryPath,
                executableName: (binaryPath as NSString).lastPathComponent
            )
            Self.logger.info(
                "Tunnel command ready for \(connectionId.uuidString, privacy: .public) on 127.0.0.1:\(port)"
            )
            return port
        }

        throw lastError
    }

    // Also ends a creation still dialing, so nothing it builds is adopted after the close returned.
    func closeTunnel(connectionId: UUID) async throws {
        creations.invalidate(connectionId)
        try await discardTunnel(connectionId: connectionId)
    }

    private func discardTunnel(connectionId: UUID) async throws {
        guard let state = tunnels.removeValue(forKey: connectionId) else { return }
        Self.runnerRegistry.withLock { $0[connectionId] = nil }
        pidRecords.removeValue(forKey: connectionId)
        persistPidRecords()
        state.runner.stop()
    }

    func closeAllTunnels() async {
        creations.invalidateAll()
        let current = tunnels
        tunnels.removeAll()
        pidRecords.removeAll()
        persistPidRecords()
        Self.runnerRegistry.withLock { $0.removeAll() }
        for (_, state) in current {
            state.runner.stop()
        }
    }

    nonisolated func terminateAllProcessesSync() {
        let runners = Self.runnerRegistry.withLock { dict -> [any SupervisedProcessRunner] in
            let values = Array(dict.values)
            dict.removeAll()
            return values
        }
        for runner in runners {
            runner.stop()
        }
    }

    func hasTunnel(connectionId: UUID) -> Bool {
        tunnels[connectionId] != nil
    }

    func getLocalPort(connectionId: UUID) -> Int? {
        tunnels[connectionId]?.localPort
    }

    // createTunnel awaits it, so a forward a crashed session left behind has released its port before a new one asks.
    func sweepStalePidsIfNeeded() async {
        if let staleSweep {
            await staleSweep.value
            return
        }
        let task = Task { await self.performStaleSweep() }
        staleSweep = task
        await task.value
    }

    private func performStaleSweep() async {
        let defaults = AppStorageEnvironment.shared.defaults
        guard let data = defaults.data(forKey: Self.stalePidsDefaultsKey),
              let records = try? JSONDecoder().decode([TunnelCommandPidRecord].self, from: data) else {
            defaults.removeObject(forKey: Self.stalePidsDefaultsKey)
            return
        }

        let survivors = await StaleProcessReaper.reap(
            records.map { $0.reaperTarget },
            timings: reaperTimings,
            signal: Self.signalProcessGroup
        )

        guard !survivors.isEmpty else {
            defaults.removeObject(forKey: Self.stalePidsDefaultsKey)
            return
        }
        let surviving = Set(survivors.map(\.pid))
        let kept = records.filter { surviving.contains($0.pid) }
        if let data = try? JSONEncoder().encode(kept) {
            defaults.set(data, forKey: Self.stalePidsDefaultsKey)
        }
    }

    // `aws ssm start-session` leaves `session-manager-plugin` holding the port, so the whole process group goes.
    nonisolated private static func signalProcessGroup(_ pid: pid_t, _ signalNumber: Int32) {
        guard pid > 1 else { return }
        if kill(-pid, signalNumber) != 0 {
            kill(pid, signalNumber)
        }
    }

    // MARK: - Private: lifecycle

    private func register(
        connectionId: UUID,
        runner: any SupervisedProcessRunner,
        port: Int,
        binaryPath: String,
        executableName: String
    ) {
        tunnels[connectionId] = TunnelState(runner: runner, localPort: port)
        Self.runnerRegistry.withLock { $0[connectionId] = runner }
        if let pid = runner.processIdentifier {
            pidRecords[connectionId] = TunnelCommandPidRecord(
                pid: pid,
                binaryPath: binaryPath,
                executableName: executableName
            )
            persistPidRecords()
        }
        startDeathWatch(connectionId: connectionId, runner: runner)
    }

    private func startDeathWatch(connectionId: UUID, runner: any SupervisedProcessRunner) {
        Task { [weak self] in
            let result = await runner.termination
            await self?.handleTermination(connectionId: connectionId, runner: runner, result: result)
        }
    }

    // A runner a newer tunnel replaced can end after that tunnel is listed; the entry is the newer one's.
    func handleTermination(connectionId: UUID, runner: any SupervisedProcessRunner, result: SubprocessTermination) async {
        guard tunnels[connectionId]?.runner === runner else { return }
        tunnels.removeValue(forKey: connectionId)
        Self.runnerRegistry.withLock { $0[connectionId] = nil }
        pidRecords.removeValue(forKey: connectionId)
        persistPidRecords()
        guard !result.wasRequested else { return }
        Self.logger.warning("Tunnel command died for connection \(connectionId.uuidString, privacy: .public)")
        await DatabaseManager.shared.handleTunnelCommandDied(connectionId: connectionId)
    }

    // MARK: - Private: readiness

    private func awaitReadiness(
        runner: any SupervisedProcessRunner,
        port: Int,
        deadline: ConnectionDeadline,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws {
        let monitor = TunnelCommandStartupMonitor()
        let stderrTask = Task {
            for await line in runner.stderrLines {
                await monitor.append(line)
            }
            await monitor.markStreamEnded()
        }
        defer { stderrTask.cancel() }

        while !deadline.isExpired {
            if await LoopbackPort.isReachable(host: "127.0.0.1", port: port) {
                return
            }
            if await monitor.streamEnded {
                throw TunnelCommandError.startupFailed(stderrTail: await monitor.tail)
            }
            let remainingNanoseconds = UInt64(max(1, deadline.remainingMilliseconds)) * 1_000_000
            try await Task.sleep(nanoseconds: min(Self.readinessPollInterval, remainingNanoseconds))
        }
        // The tail usually says why, such as an SSM target whose agent is not connected.
        throw TunnelCommandError.readinessTimeout(stderrTail: await monitor.tail)
    }

    // MARK: - Private: SSM tag target

    private func resolvingTagTarget(
        of config: TunnelCommandConfiguration,
        for connectionId: UUID,
        generation: UInt64,
        deadline: ConnectionDeadline,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws -> TunnelCommandConfiguration {
        guard config.method == .awsSSM, config.awsTargetKind == .tag else { return config }
        let tagKey = config.awsTagKey.trimmingCharacters(in: .whitespacesAndNewlines)
        let tagValue = config.awsTagValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let lookup = TunnelCommandBuilder.ssmTagLookup(for: config) else {
            throw TunnelCommandError.ssmLookupFailed(tagKey: tagKey, tagValue: tagValue, detail: "")
        }
        let binaryPath = try await resolveExecutablePath(lookup.executable)
        let environment = await childEnvironment()
        // The AWS lookup can run a credential_process, so a close during the shell read must stop it here.
        try deadline.check(endpoint: timeoutEndpoint)
        try Task.checkCancellation()
        guard creations.isNewest(generation, for: connectionId) else { throw CancellationError() }
        // AWS CLI v2 would page the JSON through `less`; v1 has no pager and refuses `--no-cli-pager`.
        var lookupEnvironment = environment
        lookupEnvironment["AWS_PAGER"] = ""
        let instanceId = try await targetResolver(
            SSMTargetLookup(
                command: ProcessCommand(
                    executable: URL(fileURLWithPath: binaryPath),
                    arguments: lookup.arguments,
                    environment: lookupEnvironment
                ),
                tagKey: tagKey,
                tagValue: tagValue,
                region: SSMTargetResolver.displayedRegion(preset: config.awsRegion, environment: environment)
            ),
            deadline,
            timeoutEndpoint
        )
        var resolved = config
        resolved.awsTargetKind = .instance
        resolved.awsTarget = instanceId
        return resolved.normalized
    }

    // MARK: - Private: executable

    private func resolveExecutablePath(_ executable: String) async throws -> String {
        guard !executable.isEmpty else { throw TunnelCommandError.commandEmpty }
        if executable.contains("/") {
            let expanded = (executable as NSString).expandingTildeInPath
            guard FileManager.default.isExecutableFile(atPath: expanded) else {
                throw TunnelCommandError.executableNotFound(executable)
            }
            return expanded
        }
        guard let resolved = await tools.executablePath(executable) else {
            throw TunnelCommandError.executableNotFound(executable)
        }
        return resolved
    }

    // Read after the lookup, so the child gets the PATH the lookup searched, even one the lookup refreshed.
    private func childEnvironment() async -> [String: String] {
        await tools.environment().applying(to: ProcessEnvironment.inherited())
    }

    // MARK: - Private: stale PID persistence

    private func persistPidRecords() {
        let records = Array(pidRecords.values)
        guard !records.isEmpty else {
            AppStorageEnvironment.shared.defaults.removeObject(forKey: Self.stalePidsDefaultsKey)
            return
        }
        do {
            let data = try JSONEncoder().encode(records)
            AppStorageEnvironment.shared.defaults.set(data, forKey: Self.stalePidsDefaultsKey)
        } catch {
            Self.logger.error("Failed to persist tunnel command PID records: \(error.publicLogShape, privacy: .public)")
        }
    }

    private static func isPortInUse(_ stderrTail: String) -> Bool {
        let lowered = stderrTail.lowercased()
        return lowered.contains("address already in use") || lowered.contains("bind: address already in use")
    }
}

typealias SSMTargetResolving = @Sendable (
    SSMTargetLookup,
    ConnectionDeadline,
    ConnectionTimeoutEndpoint
) async throws -> String

// MARK: - PID record

struct TunnelCommandPidRecord: Codable, Sendable, Equatable {
    let pid: Int32
    let binaryPath: String
    let executableName: String

    var reaperTarget: StaleProcessReaper.Target {
        StaleProcessReaper.Target(pid: pid, binaryPath: binaryPath, executableName: executableName)
    }
}

// MARK: - Startup monitor

private actor TunnelCommandStartupMonitor {
    private(set) var tail = ""
    private(set) var streamEnded = false
    private let tailCap = 2_000

    func append(_ line: String) {
        tail += line + "\n"
        if tail.count > tailCap {
            tail = String(tail.suffix(tailCap))
        }
    }

    func markStreamEnded() {
        streamEnded = true
    }
}
