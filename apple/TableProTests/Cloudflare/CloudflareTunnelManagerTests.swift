import Darwin
import Foundation
import Testing

@testable import TablePro
import TableProProcess
import TableProTestSupport

// `.ready` opens a real loopback listener, which is what the manager's readiness probe looks for.
final class FakeCloudflaredRunner: SupervisedProcessRunner, @unchecked Sendable {
    enum Behavior {
        case ready
        case browserAuth
        case startupFailure
        case neverReady
    }

    let behavior: Behavior
    private var startCalls = 0
    private var stopCalls = 0
    private var startedArgumentList: [String] = []
    private var startedEnvironmentValues: [String: String] = [:]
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

    var processIdentifier: Int32? { 4_242 }

    var startCallCount: Int {
        lock.withLock { startCalls }
    }

    var stopCallCount: Int {
        lock.withLock { stopCalls }
    }

    var startedArguments: [String] {
        lock.withLock { startedArgumentList }
    }

    var startedEnvironment: [String: String] {
        lock.withLock { startedEnvironmentValues }
    }

    func start(_ command: ProcessCommand) throws {
        _ = try ProcessLauncher.process(for: command)
        lock.withLock {
            startCalls += 1
            startedArgumentList = command.arguments
            startedEnvironmentValues = command.environment
        }

        switch behavior {
        case .ready:
            if let port = Self.parsePort(command.arguments) {
                listenerFd = Self.openListener(port: port)
            }
        case .browserAuth:
            stderrContinuation.yield(
                "INF A browser window should have opened at the following URL: https://team.cloudflareaccess.com/cdn-cgi/access/cli?redirect_url=tcp"
            )
        case .startupFailure:
            stderrContinuation.yield("ERR failed to dial origin: connection refused")
            finish(exitCode: 1)
        case .neverReady:
            break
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

    private static func parsePort(_ arguments: [String]) -> Int? {
        guard let index = arguments.firstIndex(of: "--url"), index + 1 < arguments.count else { return nil }
        return arguments[index + 1].split(separator: ":").last.flatMap { Int($0) }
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

@Suite("Cloudflare tunnel manager", .serialized)
struct CloudflareTunnelManagerTests {
    private func config(hostname: String = "db.example.com", localPort: Int? = nil) -> CloudflareConfiguration {
        CloudflareConfiguration(accessHostname: hostname, localPort: localPort, binaryPath: "/bin/echo")
    }

    @Test("createTunnel returns the allocated port once cloudflared is listening")
    func readinessSucceeds() async throws {
        let fake = FakeCloudflaredRunner(behavior: .ready)
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: ToolEnvironmentStub.nothingInstalled)
        let id = UUID()

        let port = try await manager.createTunnel(connectionId: id, config: config())

        #expect(port > 0)
        #expect(await manager.hasTunnel(connectionId: id))
        #expect(await manager.getLocalPort(connectionId: id) == port)

        try await manager.closeTunnel(connectionId: id)
        #expect(fake.stopCallCount >= 1)
        #expect(!(await manager.hasTunnel(connectionId: id)))
    }

    @Test("cloudflared found on the login shell's PATH runs with that PATH")
    func bareCloudflaredUsesShellPath() async throws {
        let fake = FakeCloudflaredRunner(behavior: .ready)
        let tools = ToolEnvironmentStub(path: "/opt/shell/bin:/usr/bin:/bin") { names, _, _ in
            names == ["cloudflared"] ? .found(path: "/opt/shell/bin/cloudflared", source: .shellPath) : .notFound(searched: [])
        }
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: tools)
        let id = UUID()
        let bare = CloudflareConfiguration(accessHostname: "db.example.com", localPort: nil, binaryPath: "")

        _ = try await manager.createTunnel(connectionId: id, config: bare)

        #expect(fake.startedEnvironment["PATH"] == "/opt/shell/bin:/usr/bin:/bin")
        try await manager.closeTunnel(connectionId: id)
    }

    @Test("A close while the login shell is still being read never starts cloudflared")
    func closeDuringEnvironmentReadNeverStarts() async throws {
        let fake = FakeCloudflaredRunner(behavior: .ready)
        let tools = PendingToolEnvironment()
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: tools)
        let id = UUID()
        let config = config()
        let creating = Task { try await manager.createTunnel(connectionId: id, config: config) }

        await tools.gate.arrived(1)
        try await manager.closeTunnel(connectionId: id)
        await tools.gate.open()

        await #expect(throws: CancellationError.self) { _ = try await creating.value }
        #expect(fake.startCallCount == 0)
        #expect(!(await manager.hasTunnel(connectionId: id)))
    }

    @Test("A cloudflared the login shell cannot find is reported before anything starts")
    func missingCloudflaredNeverStarts() async {
        let fake = FakeCloudflaredRunner(behavior: .ready)
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: ToolEnvironmentStub.nothingInstalled)
        let bare = CloudflareConfiguration(accessHostname: "db.example.com", localPort: nil, binaryPath: "")

        await #expect(throws: CloudflareTunnelError.binaryNotFound) {
            _ = try await manager.createTunnel(connectionId: UUID(), config: bare)
        }
        #expect(fake.startCallCount == 0)
    }

    // cloudflared reads a word after `--` as an origin URL, and `--hostname` already keeps `-h` a value.
    @Test("A dash-led hostname is passed as the value of --hostname, with no --")
    func dashLedHostnameStaysTheValue() async throws {
        let fake = FakeCloudflaredRunner(behavior: .ready)
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: ToolEnvironmentStub.nothingInstalled)
        let id = UUID()

        let port = try await manager.createTunnel(connectionId: id, config: config(hostname: "-h"))

        #expect(fake.startedArguments == ["access", "tcp", "--hostname", "-h", "--url", "127.0.0.1:\(port)"])
        try await manager.closeTunnel(connectionId: id)
    }

    @Test("createTunnel surfaces a browser sign-in prompt")
    func browserAuthDetected() async {
        let fake = FakeCloudflaredRunner(behavior: .browserAuth)
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: ToolEnvironmentStub.nothingInstalled)

        await #expect(throws: CloudflareTunnelError.self) {
            _ = try await manager.createTunnel(connectionId: UUID(), config: self.config())
        }
    }

    @Test("createTunnel fails when cloudflared exits during startup")
    func startupFailure() async {
        let fake = FakeCloudflaredRunner(behavior: .startupFailure)
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: ToolEnvironmentStub.nothingInstalled)

        await #expect(throws: CloudflareTunnelError.self) {
            _ = try await manager.createTunnel(connectionId: UUID(), config: self.config(localPort: 59_998))
        }
    }

    @Test("connect deadline stops cloudflared before registration")
    func deadlineStopsUnreadyProcess() async throws {
        let fake = FakeCloudflaredRunner(behavior: .neverReady)
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: ToolEnvironmentStub.nothingInstalled)
        let id = UUID()
        let creation = Task {
            let deadline = ConnectionDeadline(
                configuredSeconds: 30,
                instant: ContinuousClock.now.advanced(by: .milliseconds(500))
            )
            return try await manager.createTunnel(
                connectionId: id,
                config: self.config(),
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
            Issue.record("Expected cloudflared readiness to reach the connection deadline")
            return
        }
        #expect((error as? ConnectionTimeoutError) == ConnectionTimeoutError(
            endpoint: .tunnel("db.example.com"),
            configuredSeconds: 30
        ))
        #expect(fake.stopCallCount >= 1)
        #expect(!(await manager.hasTunnel(connectionId: id)))
    }

    @Test("missing binary throws binaryNotFound")
    func missingBinary() async {
        let manager = CloudflareTunnelManager(
            runnerFactory: { FakeCloudflaredRunner(behavior: .ready) },
            tools: ToolEnvironmentStub.nothingInstalled
        )
        let badConfig = CloudflareConfiguration(accessHostname: "db.example.com", binaryPath: "/nonexistent/cloudflared")

        await #expect(throws: CloudflareTunnelError.binaryNotFound) {
            _ = try await manager.createTunnel(connectionId: UUID(), config: badConfig)
        }
    }

    @Test("terminateAllProcessesSync stops the running tunnel")
    func terminateAllStops() async throws {
        let fake = FakeCloudflaredRunner(behavior: .ready)
        let manager = CloudflareTunnelManager(runnerFactory: { fake }, tools: ToolEnvironmentStub.nothingInstalled)
        _ = try await manager.createTunnel(connectionId: UUID(), config: config())

        manager.terminateAllProcessesSync()
        #expect(fake.stopCallCount >= 1)

        await manager.closeAllTunnels()
        #expect(AppStorageEnvironment.shared.defaults.data(forKey: "cloudflaredStalePids") == nil)
    }

    @Test("sweepStalePidsIfNeeded clears the persisted records")
    func sweepClearsRecords() async {
        let records = [CloudflaredPidRecord(pid: -1, binaryPath: "/nonexistent")]
        AppStorageEnvironment.shared.defaults.set(
            try? JSONEncoder().encode(records),
            forKey: "cloudflaredStalePids"
        )

        let manager = CloudflareTunnelManager(
            runnerFactory: { FakeCloudflaredRunner(behavior: .ready) },
            tools: ToolEnvironmentStub.nothingInstalled
        )
        await manager.sweepStalePidsIfNeeded()

        #expect(AppStorageEnvironment.shared.defaults.data(forKey: "cloudflaredStalePids") == nil)
    }
}
