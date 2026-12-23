import CLibSSH2
import Foundation
import os
@testable import TablePro
import TableProSSHConfig
import TableProSSHTransport
import TableProTestSupport
import Testing

// A shell on a channel of the tunnel's own SSH session, against this Mac's sshd, which each test starts for its one
// connection and which runs /bin/sh in place of the account's shell.
struct LibSSH2ShellTests {
    private static let size = SSHShellSize(cols: 80, rows: 24, pixelWidth: 800, pixelHeight: 480)

    private static func deadline() -> ConnectionDeadline { ConnectionDeadline(configuredSeconds: 20) }

    private static func takeReplyTurn(of session: LibSSH2SharedSession) {
        session.replyTurn.wait()
    }

    @Test("A shell gets its terminal's size, what is typed and each resize, and ends with its own code", .timeLimit(.minutes(1)))
    func typesResizesAndExits() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let shell = try await OpenShell(on: server.session)
        defer { shell.channel.close() }

        shell.type("stty size; echo term=$TERM\r")
        try await shell.shows("24 80")
        try await shell.shows("term=xterm-256color")
        shell.channel.resize(SSHShellSize(cols: 132, rows: 40, pixelWidth: 1_320, pixelHeight: 800))
        shell.type("sleep 0.2; stty size\r")
        try await shell.shows("40 132")

        shell.type("exit 7\r")
        #expect(try await shell.ended() == SSHShellEnd(code: 7, signal: nil, connectionLost: false))
        #expect(server.session.isRunning, "a shell's end leaves the tunnel's session up")
    }

    @Test("Two shells on one session each get their own bytes while one floods it", .timeLimit(.minutes(1)))
    func shellsShareTheSession() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let loud = try await OpenShell(on: server.session)
        let quiet = try await OpenShell(on: server.session)
        defer {
            loud.channel.close()
            quiet.channel.close()
        }
        loud.type("seq 1 150000; echo all-$((1+1)); exit 3\r")
        quiet.type("echo quiet-$((2+3)); kill -9 $$\r")

        try await quiet.shows("quiet-5")
        #expect(try await quiet.ended().connectionLost == false)
        try await loud.shows("all-2")
        #expect(try await loud.ended() == SSHShellEnd(code: 3, signal: nil, connectionLost: false))
    }

    @Test("The end of the SSH session ends the shell as lost", .timeLimit(.minutes(1)))
    func sessionLost() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let shell = try await OpenShell(on: server.session)
        shell.type("echo up-$((3+3))\r")
        try await shell.shows("up-6")

        server.dropConnection()

        #expect(try await shell.ended() == SSHShellEnd(code: nil, signal: nil, connectionLost: true))
        #expect(!server.session.isRunning)
        #expect(LibSSH2Shell(session: server.session, destination: "") == nil)
    }

    @Test("A session its last tunnel let go of stays until its shell ends, and opens no other", .timeLimit(.minutes(1)))
    func shellKeepsTheSession() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let shell = try await OpenShell(on: server.session)

        server.session.close()
        #expect(LibSSH2Shell(session: server.session, destination: "") == nil)
        shell.type("echo still-$((4+4))\r")
        try await shell.shows("still-8")
        #expect(server.session.isRunning)

        shell.channel.close()
        #expect(try await shell.ended().connectionLost == false)
        try await waitUntil { !server.session.isRunning }
    }

    @Test("A shell opened with no tunnel signs in as the route does and is the session's only holder", .timeLimit(.minutes(1)))
    func opensWithNoTunnel() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let chain = ResolvedSSHChain(
            config: SSHConfiguration(enabled: true, host: "127.0.0.1", port: 22, username: "tp", authMethod: .sshAgent),
            document: SSHConfigParser.parseDocumentContent(""),
            env: ResolverEnvironment(
                runShell: { _ in true }, canonicalize: { host, _ in host },
                currentLocalUser: { "tester" }, localHostname: { "Mac" }
            )
        )
        let credentials = SSHTunnelCredentials(
            sshPassword: nil, keyPassphrase: nil, totpSecret: nil, keyboardInteractivePromptProvider: nil
        )
        let destination = SSHForwardDestination.tcp(host: "db.internal", port: 5_432)
        let sessions = SSHSessions()
        // The sign-in another connection on the route already made, so the shell joins it and dials nothing.
        let route = try SSHSessionRoute(chain: chain, credentials: credentials, destination: destination)
        let other = try await sessions.acquire(route) { server.session }

        let shell = try await SSHTunnelOpener.openShell(
            connectionId: UUID(), chain: chain, credentials: credentials, destination: destination,
            sessions: sessions, deadline: Self.deadline()
        )
        #expect(await sessions.liveSessionCount == 1, "the other connection keeps its session")
        await sessions.release(route, token: other.token)
        #expect(await sessions.liveSessionCount == 0)
        #expect(server.session.isRunning, "the shell keeps it once the last connection let go")

        try await shell.openTerminal(size: Self.size, deadline: Self.deadline())
        #expect(try await shell.start(deadline: Self.deadline(), isApproved: { true }))
        shell.close()
        try await waitUntil { !server.session.isRunning }
    }

    @Test("A program that ignores the hangup does not take the session down with its shell", .timeLimit(.minutes(1)))
    func hangupIgnored() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let shell = try await OpenShell(on: server.session, closeLimitSeconds: 1)
        shell.type("trap '' HUP; echo deaf-$((5+5)); for i in 1 2 3 4 5 6 7 8 9 10; do sleep 1; done; exit\r")
        try await shell.shows("deaf-10")

        shell.channel.close()
        _ = try await shell.ended()
        try await waitUntil { server.session.openShells == 0 }
        let next = try await OpenShell(on: server.session)
        next.type("echo next-$((6+6)); exit\r")
        try await next.shows("next-12")
        #expect(try await next.ended() == SSHShellEnd(code: 0, signal: nil, connectionLost: false))
        #expect(server.session.isRunning)
    }

    @Test("An account with no terminal and a size with no room are refused, and the session stays", .timeLimit(.minutes(1)))
    func refusals() async throws {
        let server = try SSHDFixture(settings: ["PermitTTY no"])
        defer { server.stop() }
        let shell = try #require(LibSSH2Shell(session: server.session, destination: "tp@sshd"))
        defer { shell.close() }
        let empty = SSHShellSize(cols: 80, rows: 0, pixelWidth: 0, pixelHeight: 0)
        await #expect(throws: SSHShellError.emptySize) {
            try await shell.openTerminal(size: empty, deadline: Self.deadline())
        }
        await #expect(throws: SSHShellError.terminalRefused) {
            try await shell.openTerminal(size: Self.size, deadline: Self.deadline())
        }
        #expect(server.session.isRunning)
    }

    @Test("A shell closed while another waits for its reply is never started, and gives the turn back", .timeLimit(.minutes(1)))
    func closedBeforeItsTurn() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let shell = try #require(LibSSH2Shell(session: server.session, destination: "tp@sshd"))
        try await shell.openTerminal(size: Self.size, deadline: Self.deadline())
        Self.takeReplyTurn(of: server.session)
        let starting = Task {
            try await shell.start(deadline: Self.deadline(), isApproved: {
                Issue.record("a closed shell was asked about")
                return true
            })
        }
        try await waitUntil { shell.isWaiting }
        shell.close()
        await #expect(throws: CancellationError.self) { try await starting.value }
        server.session.replyTurn.signal()
        try await waitUntil { server.session.openShells == 0 }

        let held = try await OpenShell(on: server.session, approvals: [false, true])
        held.type("exit 4\r")
        #expect(try await held.ended().code == 4)
    }

    @Test("A shell closed before it was asked to start or to open leaves nothing held on the session", .timeLimit(.minutes(1)))
    func askedAfterItsClose() async throws {
        let server = try SSHDFixture()
        defer { server.stop() }
        let unstarted = try #require(LibSSH2Shell(session: server.session, destination: "tp@sshd"))
        try await unstarted.openTerminal(size: Self.size, deadline: Self.deadline())
        unstarted.close()
        await #expect(throws: CancellationError.self) {
            try await unstarted.start(deadline: Self.deadline(), isApproved: { true })
        }
        let unopened = try #require(LibSSH2Shell(session: server.session, destination: "tp@sshd"))
        unopened.close()
        await #expect(throws: CancellationError.self) {
            try await unopened.openTerminal(size: Self.size, deadline: Self.deadline())
        }

        let next = try await OpenShell(on: server.session)
        next.type("exit 5\r")
        #expect(try await next.ended().code == 5)
        server.session.close()
        try await waitUntil { !server.session.isRunning }
    }

    private final class OpenShell: Sendable {
        let channel: LibSSH2Shell
        private let near: Int32
        private let seen = OSAllocatedUnfairLock(initialState: "")
        private let end = OSAllocatedUnfairLock<SSHShellEnd?>(initialState: nil)

        init(
            on session: LibSSH2SharedSession, closeLimitSeconds: TimeInterval = 30, approvals: [Bool] = [true]
        ) async throws {
            var descriptors: [Int32] = [-1, -1]
            try #require(socketpair(AF_UNIX, SOCK_STREAM, 0, &descriptors) == 0)
            near = descriptors[0]
            channel = try #require(LibSSH2Shell(session: session, destination: "tp@sshd", closeLimitSeconds: closeLimitSeconds))
            try await channel.openTerminal(size: LibSSH2ShellTests.size, deadline: LibSSH2ShellTests.deadline())
            for approval in approvals {
                let started = try await channel.start(deadline: LibSSH2ShellTests.deadline(), isApproved: { approval })
                #expect(started == approval)
            }
            let end = end
            channel.relay(descriptor: descriptors[1]) { ended in end.withLock { $0 = ended } }
            let (near, seen) = (near, seen)
            Thread.detachNewThread {
                var buffer = [UInt8](repeating: 0, count: 65_536)
                while true {
                    let count = read(near, &buffer, buffer.count)
                    guard count > 0 else { break }
                    let text = String(bytes: buffer.prefix(count), encoding: .isoLatin1) ?? ""
                    seen.withLock { $0 = String(($0 + text).suffix(8_192)) }
                }
                Darwin.close(near)
            }
        }

        func type(_ text: String) {
            _ = text.withCString { send(near, $0, strlen($0), MSG_NOSIGNAL) }
        }

        func shows(_ text: String) async throws {
            let seen = seen
            try await waitUntil(timeout: .seconds(30)) { seen.withLock { $0.contains(text) } }
        }

        func ended() async throws -> SSHShellEnd {
            let end = end
            try await waitUntil(timeout: .seconds(30)) { end.withLock { $0 != nil } }
            return try #require(end.withLock { $0 })
        }
    }
}

private final class SSHDFixture: @unchecked Sendable {
    struct SetupFailure: Error {
        let step: String
    }

    let session: LibSSH2SharedSession
    private let folder: URL
    private let server: Process
    private let transport: Int32

    // Over a loopback socket, since macOS' sshd ends a session whose peer has no address.
    init(settings: [String] = []) throws {
        _ = LibSSH2TunnelFactory.initialized
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-sshd-\(UUID().uuidString)")
        try FileManager.default.createDirectory(
            at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]
        )
        func path(_ name: String) -> String { folder.appendingPathComponent(name).path }
        for key in ["host", "user"] {
            try Self.run("/usr/bin/ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-f", path(key)])
        }
        let lines = [
            "HostKey \(path("host"))",
            "AuthorizedKeysFile \(path("user.pub"))",
            "StrictModes no",
            "UsePAM no",
            "PasswordAuthentication no",
            "KbdInteractiveAuthentication no",
            "PidFile none",
            "ForceCommand exec /bin/sh",
        ] + settings
        try lines.joined(separator: "\n").appending("\n").write(toFile: path("config"), atomically: true, encoding: .utf8)

        let (client, accepted) = try Self.loopbackPair()
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/sbin/sshd")
        process.arguments = ["-i", "-f", path("config")]
        let socket = FileHandle(fileDescriptor: accepted, closeOnDealloc: true)
        process.standardInput = socket
        process.standardOutput = socket
        process.standardError = FileHandle.nullDevice
        try process.run()
        try socket.close()

        guard let handle = tablepro_libssh2_session_init() else { throw SetupFailure(step: "session") }
        libssh2_session_set_blocking(handle, 1)
        guard LibSSH2Handshake.perform(handle, socket: client) == nil else { throw SetupFailure(step: "handshake") }
        let user = NSUserName()
        let signedIn = libssh2_userauth_publickey_fromfile_ex(
            handle, user, UInt32(user.utf8.count), path("user.pub"), path("user"), ""
        )
        guard signedIn == 0 else { throw SetupFailure(step: "sign-in \(signedIn)") }

        self.folder = folder
        server = process
        transport = client
        let route = DialedSSHRoute(
            input: SSHConfiguration().publishedRouteInput,
            hops: [],
            target: PublishedSSHRoute.Target(alias: "sshd", host: "127.0.0.1", port: 22, username: user)
        )
        session = LibSSH2SharedSession(
            chain: LibSSH2TunnelFactory.AuthenticatedChain(
                session: handle,
                socketFD: client,
                timeoutEndpoint: .tunnel("sshd"),
                jumpHops: [],
                dialedRoute: route
            ),
            label: "test"
        )
        session.start()
    }

    func dropConnection() {
        shutdown(transport, SHUT_RDWR)
    }

    func stop() {
        session.close()
        server.terminate()
        try? FileManager.default.removeItem(at: folder)
    }

    private static func run(_ tool: String, _ arguments: [String]) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw SetupFailure(step: tool) }
    }

    private static func loopbackPair() throws -> (client: Int32, server: Int32) {
        let listener = try LibSSH2TunnelFactory.bindLocalListener(candidates: [0])
        defer { Darwin.close(listener.descriptor) }
        var address = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(listener.descriptor, $0, &length) }
        }
        let client = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        let connected = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(client, $0, length) }
        }
        guard named == 0, client >= 0, connected == 0 else { throw SetupFailure(step: "connect") }
        _ = fcntl(client, F_SETFD, FD_CLOEXEC)
        var ready = pollfd(fd: listener.descriptor, events: Int16(POLLIN), revents: 0)
        guard poll(&ready, 1, 5_000) == 1 else { throw SetupFailure(step: "accept") }
        let accepted = accept(listener.descriptor, nil, nil)
        guard accepted >= 0 else { throw SetupFailure(step: "accept") }
        _ = fcntl(accepted, F_SETFL, fcntl(accepted, F_GETFL, 0) & ~O_NONBLOCK)
        _ = fcntl(accepted, F_SETFD, FD_CLOEXEC)
        return (client, accepted)
    }
}
