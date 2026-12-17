import Darwin
import Foundation
import Testing

@testable import TablePro
import TableProProcess
import TableProTestSupport

// `.ready` opens a real loopback listener on the port the arguments name, which is what the readiness probe looks for.
final class FakeTunnelCommandRunner: SupervisedProcessRunner, @unchecked Sendable {
    enum Behavior {
        case ready
        case exitsDuringStartup(String)
        case neverReady
        case printsAndStalls(String)
    }

    let behavior: Behavior
    private var startCalls = 0
    private var stopCalls = 0
    private(set) var startedBinaryPath: String?
    private(set) var startedArguments: [String] = []
    private(set) var startedEnvironment: [String: String] = [:]
    private var listenerFd: Int32?

    let stderrLines: AsyncStream<String>
    private let stderrContinuation: AsyncStream<String>.Continuation

    private let lock = NSLock()
    private var requested = false
    private var terminationResult: SubprocessTermination?
    private var terminationContinuation: CheckedContinuation<SubprocessTermination, Never>?

    init(behavior: Behavior) {
        self.behavior = behavior
        var continuation: AsyncStream<String>.Continuation!
        stderrLines = AsyncStream<String> { continuation = $0 }
        stderrContinuation = continuation
    }

    var processIdentifier: Int32? { 4_243 }

    var startCallCount: Int {
        lock.withLock { startCalls }
    }

    var stopCallCount: Int {
        lock.withLock { stopCalls }
    }

    // Validates as the real runner does, so a command built with the wrong authorship fails here too.
    func start(_ command: ProcessCommand) throws {
        _ = try ProcessLauncher.process(for: command)
        lock.lock()
        startCalls += 1
        startedBinaryPath = command.executable.path
        startedArguments = command.arguments
        startedEnvironment = command.environment
        lock.unlock()

        switch behavior {
        case .ready:
            if let port = Self.parsePort(command.arguments) {
                listenerFd = Self.openListener(port: port)
            }
        case .exitsDuringStartup(let message):
            stderrContinuation.yield(message)
            finish(exitCode: 1)
        case .neverReady:
            break
        case .printsAndStalls(let message):
            stderrContinuation.yield(message)
        }
    }

    func stop() {
        lock.lock()
        requested = true
        stopCalls += 1
        lock.unlock()
        if let fd = listenerFd {
            close(fd)
            listenerFd = nil
        }
        finish(exitCode: 0)
    }

    var termination: SubprocessTermination {
        get async {
            await withCheckedContinuation { continuation in
                lock.lock()
                if let cached = terminationResult {
                    lock.unlock()
                    continuation.resume(returning: cached)
                    return
                }
                terminationContinuation = continuation
                lock.unlock()
            }
        }
    }

    private func finish(exitCode: Int32) {
        lock.lock()
        if terminationResult != nil {
            lock.unlock()
            return
        }
        let result = SubprocessTermination(exitCode: exitCode, wasRequested: requested)
        terminationResult = result
        let pending = terminationContinuation
        terminationContinuation = nil
        lock.unlock()
        stderrContinuation.finish()
        pending?.resume(returning: result)
    }

    // `--listen <port>` for a custom command, `localPortNumber=<port>` inside an SSM preset's `--parameters=`.
    private static func parsePort(_ arguments: [String]) -> Int? {
        if let index = arguments.firstIndex(of: "--listen"), index + 1 < arguments.count {
            return Int(arguments[index + 1])
        }
        let parameters = arguments.first { $0.hasPrefix("--parameters=") }?.dropFirst("--parameters=".count) ?? ""
        let local = parameters.split(separator: ",").first { $0.hasPrefix("localPortNumber=") }
        return local.flatMap { Int($0.dropFirst("localPortNumber=".count)) }
    }

    private static func openListener(port: Int) -> Int32? {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        guard descriptor >= 0 else { return nil }
        var reuse: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = in_port_t(port).bigEndian
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0, listen(descriptor, 4) == 0 else {
            close(descriptor)
            return nil
        }
        return descriptor
    }
}

// Hands out one runner per start, each with the next behavior, so a port retry gets a fresh one.
final class FakeTunnelCommandRunnerQueue: @unchecked Sendable {
    private let lock = NSLock()
    private var behaviors: [FakeTunnelCommandRunner.Behavior]
    private var made: [FakeTunnelCommandRunner] = []

    init(_ behaviors: [FakeTunnelCommandRunner.Behavior]) {
        self.behaviors = behaviors
    }

    var runners: [FakeTunnelCommandRunner] {
        lock.withLock { made }
    }

    func next() -> FakeTunnelCommandRunner {
        lock.withLock {
            let runner = FakeTunnelCommandRunner(behavior: behaviors.isEmpty ? .ready : behaviors.removeFirst())
            made.append(runner)
            return runner
        }
    }
}

final class SSMTargetResolverStub: @unchecked Sendable {
    private let lock = NSLock()
    private let answer: Result<String, any Error>
    private var received: [SSMTargetLookup] = []

    init(_ answer: Result<String, any Error>) {
        self.answer = answer
    }

    var lookups: [SSMTargetLookup] {
        lock.withLock { received }
    }

    func resolve(_ lookup: SSMTargetLookup) throws -> String {
        lock.withLock { received.append(lookup) }
        return try answer.get()
    }
}

// A miss refreshes the login shell, so the PATH after the lookup is not the one before it.
private struct RefreshingLookup: ToolEnvironmentProviding {
    static let refreshedPath = "/opt/refreshed/bin:/usr/bin:/bin"
    let shell = ChangingToolEnvironment(path: "/usr/bin:/bin")

    func environment() async -> ToolEnvironment {
        await shell.environment()
    }

    func locate(_ names: [String], family: ToolFamily, overridePath: String?) async -> ToolLocation {
        shell.path = Self.refreshedPath
        return .found(path: "/opt/refreshed/bin/\(names.first ?? "")", source: .shellPath)
    }
}

@Suite("Tunnel command manager", .serialized)
struct TunnelCommandManagerTests {
    private func customConfig(command: String = "/bin/echo --listen {port}") -> TunnelCommandConfiguration {
        TunnelCommandConfiguration(method: .custom, command: command)
    }

    private func tagConfig() -> TunnelCommandConfiguration {
        TunnelCommandConfiguration(
            method: .awsSSM,
            awsTargetKind: .tag,
            awsTagKey: "Name",
            awsTagValue: "db-bastion",
            awsProfile: "prod",
            awsRegion: "eu-west-1"
        )
    }

    private static let shellPath = "/opt/shell/bin:/usr/bin:/bin"

    private static let tools = ToolEnvironmentStub(path: shellPath) { names, _, _ in
        .found(path: "/usr/local/bin/\(names.first ?? "")", source: .shellPath)
    }

    private static let noTools = ToolEnvironmentStub(path: shellPath) { _, _, _ in
        .notFound(searched: ["/opt/shell/bin", "/usr/bin", "/bin"])
    }

    @Test("createTunnel returns the port the command was told to listen on")
    func readinessSucceeds() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)
        let id = UUID()

        let port = try await manager.createTunnel(
            connectionId: id, config: customConfig(), remoteHost: "db.internal", remotePort: 5_432
        )

        #expect(port > 0)
        #expect(fake.startedBinaryPath == "/bin/echo")
        #expect(fake.startedArguments == ["--listen", String(port)])
        #expect(await manager.hasTunnel(connectionId: id))
        #expect(await manager.getLocalPort(connectionId: id) == port)

        try await manager.closeTunnel(connectionId: id)
        #expect(fake.stopCallCount >= 1)
        #expect(!(await manager.hasTunnel(connectionId: id)))
    }

    @Test("the command is launched with the login shell's PATH")
    func launchesWithShellPath() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)
        _ = try await manager.createTunnel(
            connectionId: UUID(), config: customConfig(), remoteHost: "h", remotePort: 1
        )
        #expect(fake.startedEnvironment["PATH"] == Self.shellPath)
        await manager.closeAllTunnels()
    }

    @Test("a close while the login shell is still being read never starts the command")
    func closeDuringEnvironmentReadNeverStarts() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let tools = PendingToolEnvironment(path: Self.shellPath)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: tools)
        let id = UUID()
        let config = customConfig()
        let creating = Task {
            try await manager.createTunnel(connectionId: id, config: config, remoteHost: "h", remotePort: 1)
        }
        await tools.gate.arrived(1)

        try await manager.closeTunnel(connectionId: id)
        await tools.gate.open()

        await #expect(throws: CancellationError.self) { try await creating.value }
        #expect(fake.startCallCount == 0)
        #expect(!(await manager.hasTunnel(connectionId: id)))
    }

    @Test("the command gets the PATH its lookup searched, even one the lookup refreshed")
    func childPathIsTheLookupsPath() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let tools = RefreshingLookup()
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: tools)
        _ = try await manager.createTunnel(
            connectionId: UUID(), config: customConfig(command: "forward --listen {port}"), remoteHost: "h", remotePort: 1
        )
        #expect(fake.startedBinaryPath == "/opt/refreshed/bin/forward")
        #expect(fake.startedEnvironment["PATH"] == RefreshingLookup.refreshedPath)
        await manager.closeAllTunnels()
    }

    @Test("a custom command may name a shell, since the user wrote it")
    func customCommandMayNameAShell() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)
        let id = UUID()

        let port = try await manager.createTunnel(
            connectionId: id,
            config: customConfig(command: "/bin/sh -c : --listen {port}"),
            remoteHost: "h",
            remotePort: 1
        )

        #expect(fake.startedBinaryPath == "/bin/sh")
        #expect(fake.startedArguments == ["-c", ":", "--listen", String(port)])
        try await manager.closeTunnel(connectionId: id)
    }

    @Test("an imported host that is not a DNS name or IP address never reaches a command that uses {host}")
    func unsafeHostNeverStarts() async {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)

        await #expect(throws: TunnelCommandRefusal.hostNotAllowed("a;id")) {
            _ = try await manager.createTunnel(
                connectionId: UUID(),
                config: self.customConfig(command: "/bin/sh -c 'exec nc {host} {remotePort}' --listen {port}"),
                remoteHost: "a;id",
                remotePort: 5_432
            )
        }
        #expect(fake.startCallCount == 0)
    }

    @Test("a command that exits during startup fails with its stderr")
    func startupFailureCarriesStderr() async {
        let fake = FakeTunnelCommandRunner(behavior: .exitsDuringStartup("error: pods \"pg\" not found"))
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)

        await #expect(throws: TunnelCommandError.self) {
            _ = try await manager.createTunnel(
                connectionId: UUID(), config: self.customConfig(), remoteHost: "h", remotePort: 1
            )
        }
    }

    @Test("a missing executable path is reported before anything starts")
    func missingExecutablePath() async {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)

        await #expect(throws: TunnelCommandError.executableNotFound("/nonexistent/forward")) {
            _ = try await manager.createTunnel(
                connectionId: UUID(),
                config: self.customConfig(command: "/nonexistent/forward --listen {port}"),
                remoteHost: "h",
                remotePort: 1
            )
        }
        #expect(fake.startCallCount == 0)
    }

    @Test("a bare tool name that is not on PATH is reported by name")
    func missingToolOnPath() async {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.noTools)

        await #expect(throws: TunnelCommandError.executableNotFound("kubectl")) {
            _ = try await manager.createTunnel(
                connectionId: UUID(),
                config: TunnelCommandConfiguration(method: .kubectl, kubernetesResource: "service/pg"),
                remoteHost: "h",
                remotePort: 5_432
            )
        }
        #expect(fake.startCallCount == 0)
    }

    @Test("a missing tool's advice points at the login shell's PATH, and a missing path at the path")
    func missingToolAdvice() {
        let advice = String(localized: "Give its full path in the connection, or put its folder on your login shell's PATH.")
        #expect(TunnelCommandError.executableNotFound("kubectl").recoverySuggestion?.hasSuffix(advice) == true)
        #expect(
            TunnelCommandError.executableNotFound("/opt/tools/kubectl").recoverySuggestion
                == String(localized: "Check the path in the connection.")
        )
    }

    @Test("a command missing the local port placeholder never starts")
    func missingPlaceholderNeverStarts() async {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)

        await #expect(throws: TunnelCommandError.missingLocalPortPlaceholder) {
            _ = try await manager.createTunnel(
                connectionId: UUID(),
                config: self.customConfig(command: "/bin/echo --listen 5432"),
                remoteHost: "h",
                remotePort: 1
            )
        }
        #expect(fake.startCallCount == 0)
    }

    // The tunnel is not registered yet, so nothing else would close it and it would hold its port until the next sweep.
    @Test("cancelling the connect stops the command it started")
    func cancellationStopsTheCommand() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .neverReady)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)

        let task = Task {
            try await manager.createTunnel(
                connectionId: UUID(), config: self.customConfig(), remoteHost: "h", remotePort: 1
            )
        }
        defer {
            task.cancel()
            fake.stop()
        }

        try await waitUntil { fake.startCallCount > 0 }
        task.cancel()
        let result = try #require(await BoundedCall.result(within: .seconds(2)) {
            await task.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected cancellation to stop tunnel command creation")
            return
        }
        #expect(error is CancellationError)

        #expect(fake.stopCallCount >= 1)
    }

    @Test("connect deadline stops the command before registration")
    func deadlineStopsTheCommand() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .neverReady)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)
        let id = UUID()
        let creation = Task {
            let deadline = ConnectionDeadline(
                configuredSeconds: 30,
                instant: ContinuousClock.now.advanced(by: .milliseconds(500))
            )
            return try await manager.createTunnel(
                connectionId: id,
                config: self.customConfig(),
                remoteHost: "db.internal",
                remotePort: 5_432,
                deadline: deadline
            )
        }
        defer {
            creation.cancel()
            fake.stop()
        }

        try await waitUntil { fake.startCallCount > 0 }
        let result = try #require(await BoundedCall.result(within: .seconds(2)) {
            await creation.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected tunnel command readiness to reach the connection deadline")
            return
        }
        #expect((error as? TunnelCommandError) == .readinessTimeout(stderrTail: ""))
        #expect(fake.stopCallCount >= 1)
        #expect(!(await manager.hasTunnel(connectionId: id)))
    }

    @Test("a command that never opens its port reports what it printed when the deadline passes")
    func deadlineCarriesTheStderrTail() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .printsAndStalls("TargetNotConnected: i-0123 is not connected."))
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)
        let creation = Task {
            try await manager.createTunnel(
                connectionId: UUID(),
                config: self.customConfig(),
                remoteHost: "db.internal",
                remotePort: 5_432,
                deadline: ConnectionDeadline(configuredSeconds: 30, instant: ContinuousClock.now.advanced(by: .milliseconds(500)))
            )
        }
        defer {
            creation.cancel()
            fake.stop()
        }

        let result = try #require(await BoundedCall.result(within: .seconds(2)) {
            await creation.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected tunnel command readiness to reach the connection deadline")
            return
        }
        #expect((error as? TunnelCommandError) == .readinessTimeout(
            stderrTail: "TargetNotConnected: i-0123 is not connected.\n"
        ))
        #expect(fake.stopCallCount >= 1)
    }

    @Test("a close while the login shell is read never runs the SSM tag lookup")
    func closeDuringEnvironmentReadNeverLooksUpTag() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let resolver = SSMTargetResolverStub(.success("i-0123456789abcdef0"))
        let tools = PendingToolEnvironment(answer: Self.tools)
        let manager = TunnelCommandManager(
            runnerFactory: { fake },
            tools: tools,
            targetResolver: { lookup, _, _ in try resolver.resolve(lookup) }
        )
        let id = UUID()
        let config = tagConfig()
        let creating = Task {
            try await manager.createTunnel(connectionId: id, config: config, remoteHost: "db.internal", remotePort: 5_432)
        }

        await tools.gate.arrived(1)
        try await manager.closeTunnel(connectionId: id)
        await tools.gate.open()

        await #expect(throws: CancellationError.self) { try await creating.value }
        #expect(resolver.lookups.isEmpty)
        #expect(fake.startCallCount == 0)
    }

    @Test("a tag target is looked up once and its instance survives a port retry")
    func tagTargetResolvedOnceAcrossPortRetries() async throws {
        let queue = FakeTunnelCommandRunnerQueue([.exitsDuringStartup("bind: address already in use"), .ready])
        let resolver = SSMTargetResolverStub(.success("i-0123456789abcdef0"))
        let manager = TunnelCommandManager(
            runnerFactory: { queue.next() },
            tools: Self.tools,
            targetResolver: { lookup, _, _ in try resolver.resolve(lookup) }
        )

        _ = try await manager.createTunnel(
            connectionId: UUID(), config: tagConfig(), remoteHost: "db.internal", remotePort: 5_432
        )

        let lookup = try #require(resolver.lookups.first)
        #expect(resolver.lookups.count == 1)
        #expect(lookup.command.executable.path == "/usr/local/bin/aws")
        #expect(lookup.command.arguments == [
            "ssm",
            "describe-instance-information",
            #"--filters=[{"Key":"tag:Name","Values":["db-bastion"]}]"#,
            "--output=json",
            "--profile=prod",
            "--region=eu-west-1"
        ])
        #expect(lookup.tagKey == "Name")
        #expect(lookup.tagValue == "db-bastion")
        #expect(lookup.region == "eu-west-1")
        #expect(lookup.command.environment["AWS_PAGER"] == "")
        #expect(lookup.command.environment["PATH"] == Self.shellPath)

        let runners = queue.runners
        #expect(runners.count == 2)
        for runner in runners {
            #expect(runner.startedBinaryPath == "/usr/local/bin/aws")
            #expect(runner.startedArguments.contains("--target=i-0123456789abcdef0"))
            #expect(runner.startedArguments.contains("start-session"))
            #expect(runner.startedEnvironment["PATH"] == Self.shellPath)
        }
        await manager.closeAllTunnels()
    }

    @Test("an instance target is never looked up")
    func instanceTargetIsNotLookedUp() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let resolver = SSMTargetResolverStub(.success("i-ffffffffffffffff0"))
        let manager = TunnelCommandManager(
            runnerFactory: { fake },
            tools: Self.tools,
            targetResolver: { lookup, _, _ in try resolver.resolve(lookup) }
        )

        _ = try await manager.createTunnel(
            connectionId: UUID(),
            config: TunnelCommandConfiguration(method: .awsSSM, awsTarget: "i-0123456789abcdef0"),
            remoteHost: "db.internal",
            remotePort: 5_432
        )

        #expect(resolver.lookups.isEmpty)
        #expect(fake.startedArguments.contains("--target=i-0123456789abcdef0"))
        await manager.closeAllTunnels()
    }

    @Test("a failed lookup is the connect's error and nothing starts")
    func lookupFailureSurfaces() async {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let notFound = TunnelCommandError.ssmTargetNotFound(tagKey: "Name", tagValue: "db-bastion", region: "eu-west-1")
        let resolver = SSMTargetResolverStub(.failure(notFound))
        let manager = TunnelCommandManager(
            runnerFactory: { fake },
            tools: Self.tools,
            targetResolver: { lookup, _, _ in try resolver.resolve(lookup) }
        )

        await #expect(throws: notFound) {
            _ = try await manager.createTunnel(
                connectionId: UUID(), config: self.tagConfig(), remoteHost: "db.internal", remotePort: 5_432
            )
        }
        #expect(fake.startCallCount == 0)
    }

    @Test("a missing aws is reported before the lookup runs")
    func lookupNeedsTheExecutable() async {
        let resolver = SSMTargetResolverStub(.success("i-0123456789abcdef0"))
        let manager = TunnelCommandManager(
            runnerFactory: { FakeTunnelCommandRunner(behavior: .ready) },
            tools: Self.noTools,
            targetResolver: { lookup, _, _ in try resolver.resolve(lookup) }
        )

        await #expect(throws: TunnelCommandError.executableNotFound("aws")) {
            _ = try await manager.createTunnel(
                connectionId: UUID(), config: self.tagConfig(), remoteHost: "db.internal", remotePort: 5_432
            )
        }
        #expect(resolver.lookups.isEmpty)
    }

    @Test("a close that lands during the lookup keeps the session from starting")
    func closeDuringLookupIsNotAdopted() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let gate = AsyncGate()
        let manager = TunnelCommandManager(
            runnerFactory: { fake },
            tools: Self.tools,
            targetResolver: { _, _, _ in
                await gate.wait()
                return "i-0123456789abcdef0"
            }
        )
        let id = UUID()
        let creation = Task {
            try await manager.createTunnel(
                connectionId: id, config: self.tagConfig(), remoteHost: "db.internal", remotePort: 5_432
            )
        }
        defer { creation.cancel() }

        await gate.arrived(1)
        try await manager.closeTunnel(connectionId: id)
        await gate.open()

        let result = try #require(await BoundedCall.result(within: .seconds(2)) {
            await creation.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected the closed attempt not to adopt a tunnel")
            return
        }
        #expect(error is CancellationError)
        #expect(fake.startCallCount == 0)
        #expect(!(await manager.hasTunnel(connectionId: id)))
    }

    @Test("terminateAllProcessesSync stops the running command")
    func terminateAllStops() async throws {
        let fake = FakeTunnelCommandRunner(behavior: .ready)
        let manager = TunnelCommandManager(runnerFactory: { fake }, tools: Self.tools)
        _ = try await manager.createTunnel(
            connectionId: UUID(), config: customConfig(), remoteHost: "h", remotePort: 1
        )

        manager.terminateAllProcessesSync()
        #expect(fake.stopCallCount >= 1)

        await manager.closeAllTunnels()
        #expect(AppStorageEnvironment.shared.defaults.data(forKey: "tunnelCommandStalePids") == nil)
    }

    @Test("sweepStalePidsIfNeeded clears records for processes that are gone")
    func sweepClearsRecords() async {
        let records = [TunnelCommandPidRecord(pid: -1, binaryPath: "/nonexistent", executableName: "kubectl")]
        AppStorageEnvironment.shared.defaults.set(
            try? JSONEncoder().encode(records), forKey: "tunnelCommandStalePids"
        )

        let manager = TunnelCommandManager(runnerFactory: { FakeTunnelCommandRunner(behavior: .ready) }, tools: Self.tools)
        await manager.sweepStalePidsIfNeeded()

        #expect(AppStorageEnvironment.shared.defaults.data(forKey: "tunnelCommandStalePids") == nil)
    }
}
