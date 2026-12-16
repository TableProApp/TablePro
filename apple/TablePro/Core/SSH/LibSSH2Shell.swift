import CLibSSH2
import Foundation
import os
import TableProCoreTypes
import TableProSSHTransport

// A login shell on one more channel of the SSH session a connection's tunnel signed in (core ADR 0144). It keeps that
// session until it ends, past a reconnect that replaced the tunnel. Whoever makes one closes it.
final class LibSSH2Shell: SSHShellChannel, @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "SSHShell")

    // The type the app's terminal emulates. IUTF8 (42) on and VERASE (3) the byte its Backspace sends; 0 ends the list
    // (RFC 4254, 8; RFC 8160).
    private static let terminalType = "xterm-256color"
    private static let terminalModes: [CChar] = [42, 0, 0, 0, 1, 3, 0, 0, 0, 0x7F, 0]
    private static let relayBufferSize = 32_768

    let destination: String
    private let session: LibSSH2SharedSession
    private let closeLimitSeconds: TimeInterval

    // Serial, since each call blocks until libssh2 is done with it: the open, each request and size, and the free last.
    private let work = DispatchQueue(label: "com.TablePro.ssh.shell", qos: .userInitiated)
    private var channel: OpaquePointer?
    private var isReleased = false
    private var holdsReplyTurn = false

    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State {
        var isClosed = false
        var isRelaying = false
        var isOver = false
        var relay: SSHSessionPump.RelayID?
        var size: SSHShellSize?
        var isResizing = false
        var waiting: Task<Void, any Error>?
    }

    init?(
        session: LibSSH2SharedSession,
        destination: String,
        closeLimitSeconds: TimeInterval = LibSSH2ChannelFree.deadlineSeconds
    ) {
        guard session.admitShell() else { return nil }
        self.closeLimitSeconds = closeLimitSeconds
        self.session = session
        self.destination = destination
    }

    func openTerminal(size: SSHShellSize, deadline: ConnectionDeadline) async throws {
        guard size.cols > 0, size.rows > 0 else { throw SSHShellError.emptySize }
        state.withLock { $0.size = size }
        try await waiting(until: deadline) { [self] in
            guard !isClosed else { throw CancellationError() }
            let opened = try openChannel(deadline: deadline)
            channel = opened
            // A server gives a terminal one stream; a forced command's errors can still come on the other.
            session.pump.perform {
                _ = libssh2_channel_handle_extended_data2(opened, LIBSSH2_CHANNEL_EXTENDED_DATA_MERGE)
            }
            try takeReplyTurn(until: deadline)
            try ask(orThrow: .terminalRefused, until: deadline) { channel in
                Self.terminalModes.withUnsafeBufferPointer { modes in
                    libssh2_channel_request_pty_ex(
                        channel,
                        Self.terminalType,
                        UInt32(Self.terminalType.utf8.count),
                        modes.baseAddress,
                        UInt32(modes.count),
                        Int32(size.cols),
                        Int32(size.rows),
                        Int32(size.pixelWidth),
                        Int32(size.pixelHeight)
                    )
                }
            }
        }
    }

    func start(deadline: ConnectionDeadline, isApproved: @escaping @MainActor @Sendable () -> Bool) async throws -> Bool {
        try await waiting(until: deadline) { [self] in try takeReplyTurn(until: deadline) }
        guard await isApproved() else {
            work.async { self.giveReplyTurnBack() }
            return false
        }
        try await waiting(until: deadline) { [self] in
            try ask(orThrow: .shellRefused, until: deadline) { libssh2_channel_process_startup($0, "shell", 5, nil, 0) }
        }
        return true
    }

    func relay(descriptor: Int32, onEnd: @escaping @Sendable (SSHShellEnd) -> Void) {
        work.async { [self] in
            let relays = state.withLock { state -> Bool in
                guard !state.isClosed, !state.isRelaying, !state.isOver else { return false }
                state.isRelaying = true
                return true
            }
            guard relays, let channel else {
                if relays { state.withLock { $0.isRelaying = false } }
                Darwin.close(descriptor)
                onEnd(SSHShellEnd(code: nil, signal: nil, connectionLost: false))
                return
            }
            let io = LibSSH2ShellChannelIO(channel: channel, session: session.session) { [weak self] in
                self?.watchForClose()
            }
            let id = session.pump.relay(localFD: descriptor, channel: io, bufferSize: Self.relayBufferSize) { termination in
                self.relayEnded(termination, channel: io, onEnd: onEnd)
            }
            let closed = state.withLock { state -> Bool in
                state.relay = id
                return state.isClosed
            }
            if closed { session.pump.endRelay(id) }
        }
    }

    func resize(_ size: SSHShellSize) {
        let starts = state.withLock { state -> Bool in
            guard state.size != size, !state.isClosed, !state.isOver else { return false }
            state.size = size
            guard !state.isResizing else { return false }
            state.isResizing = true
            return true
        }
        guard starts else { return }
        work.async { [self] in
            var sent: SSHShellSize?
            while let next = nextSize(after: sent), let channel {
                sent = next
                _ = session.request(on: channel) {
                    libssh2_channel_request_pty_size_ex(
                        channel, Int32(next.cols), Int32(next.rows), Int32(next.pixelWidth), Int32(next.pixelHeight)
                    )
                }
            }
        }
    }

    func close() {
        let (first, relay, waiting) = state.withLock { state -> (Bool, SSHSessionPump.RelayID?, Task<Void, any Error>?) in
            guard !state.isClosed else { return (false, nil, nil) }
            state.isClosed = true
            return (true, state.relay, state.waiting)
        }
        guard first else { return }
        waiting?.cancel()
        if let relay { session.pump.endRelay(relay) }
        work.async { self.release() }
    }

    var isWaiting: Bool {
        state.withLock { $0.waiting != nil }
    }

    private var isClosed: Bool {
        state.withLock { $0.isClosed }
    }

    // Past the deadline, a cancel or a close the caller goes on while a request already sent runs to its end on `work`.
    private func waiting(until deadline: ConnectionDeadline, _ body: @escaping @Sendable () throws -> Void) async throws {
        let wait = Task { [work] in
            try await runCancellableBlocking(
                on: work,
                deadline: .milliseconds(max(1, deadline.remainingMilliseconds)),
                timeoutError: { SSHShellError.timedOut },
                work: body
            )
        }
        let closed = state.withLock { state -> Bool in
            state.waiting = wait
            return state.isClosed
        }
        if closed { wait.cancel() }
        defer { state.withLock { $0.waiting = nil } }
        try await withTaskCancellationHandler { try await wait.value } onCancel: { wait.cancel() }
    }

    // On `work`, as is the turn's return. `release` gives back one that a caller who stopped waiting left held.
    private func takeReplyTurn(until deadline: ConnectionDeadline) throws {
        // Past a close `release` may have run already, so nothing would give the turn back.
        guard !isClosed else { throw CancellationError() }
        while session.replyTurn.wait(timeout: .now() + .milliseconds(100)) == .timedOut {
            guard session.isRunning else { throw SSHShellError.connectionLost }
            guard !isClosed else { throw CancellationError() }
            guard !deadline.isExpired else { throw SSHShellError.timedOut }
        }
        holdsReplyTurn = true
    }

    private func giveReplyTurnBack() {
        guard holdsReplyTurn else { return }
        holdsReplyTurn = false
        session.replyTurn.signal()
    }

    private func openChannel(deadline: ConnectionDeadline) throws -> OpaquePointer {
        let outcome = session.openSessionChannel(deadline: deadline, isActive: { [weak self] in self?.isClosed == false })
        switch outcome {
        case .opened(let channel):
            return channel
        case .failed(let code, _):
            throw LibSSH2SharedSession.isTransportFailure(code) ? SSHShellError.connectionLost : .shellRefused
        case .timedOut:
            throw SSHShellError.timedOut
        case .cancelled:
            guard session.isRunning else { throw SSHShellError.connectionLost }
            throw deadline.isExpired ? SSHShellError.timedOut : CancellationError()
        }
    }

    // Holding the reply turn. Nothing is sent for a caller that closed the shell or stopped waiting before its turn came.
    private func ask(
        orThrow refusal: SSHShellError, until deadline: ConnectionDeadline, _ attempt: (OpaquePointer) -> Int32
    ) throws {
        defer { giveReplyTurnBack() }
        guard let channel, !isClosed else { throw CancellationError() }
        guard !deadline.isExpired else { throw SSHShellError.timedOut }
        switch session.request(on: channel, { attempt(channel) }) {
        case .granted: return
        case .refused: throw refusal
        case .sessionEnded: throw SSHShellError.connectionLost
        }
    }

    private func nextSize(after sent: SSHShellSize?) -> SSHShellSize? {
        state.withLock { state in
            guard let size = state.size, size != sent, !state.isClosed, !state.isOver else {
                state.isResizing = false
                return nil
            }
            return size
        }
    }

    private func relayEnded(
        _ termination: RelayTermination,
        channel io: LibSSH2ShellChannelIO,
        onEnd: @Sendable (SSHShellEnd) -> Void
    ) {
        let end = readEnd(termination, channel: io)
        state.withLock { state in
            state.isRelaying = false
            state.isOver = true
        }
        if termination == .transportHangup { session.markDead() }
        Self.logger.info("An SSH shell ended as \(String(describing: termination), privacy: .public)")
        onEnd(end)
        work.async { self.release() }
    }

    // libssh2 keeps 0 for a status the server never sent, so a 0 counts only once the server closed the channel.
    private func readEnd(_ termination: RelayTermination, channel io: LibSSH2ShellChannelIO) -> SSHShellEnd {
        let (status, signalName, serverClosed) = session.pump.perform { () -> (Int32, String?, Bool) in
            (
                libssh2_channel_get_exit_status(io.channel),
                LibSSH2ExecChannel.exitSignal(channel: io.channel, session: session.session),
                io.sawClose
            )
        }
        let endedItself = serverClosed || status != 0 || signalName != nil
        return SSHShellEnd(
            code: endedItself && signalName == nil ? status : nil,
            signal: signalName.flatMap(Self.signalNumber),
            connectionLost: !endedItself && !isClosed && (termination == .transportHangup || !session.isRunning)
        )
    }

    // The numbers every Unix gives these names. USR1's differs between them, and a server's own name has none.
    static func signalNumber(_ name: String) -> Int32? {
        switch name {
        case "HUP": 1
        case "INT": 2
        case "QUIT": 3
        case "ILL": 4
        case "ABRT": 6
        case "FPE": 8
        case "KILL": 9
        case "SEGV": 11
        case "PIPE": 13
        case "ALRM": 14
        case "TERM": 15
        default: nil
        }
    }

    // Another channel's call can take this one's CLOSE off the transport and leave nothing that wakes it, so the wait
    // for it looks again on a timer. Any call on the pump serves every relay.
    private func watchForClose() {
        Task.detached { [weak self] in
            var pause = Duration.milliseconds(100)
            while let self, !self.state.withLock({ $0.isOver }) {
                try? await Task.sleep(for: pause)
                await self.session.pump.performAsync {}
                pause = min(pause * 2, .seconds(1))
            }
        }
    }

    private func release() {
        giveReplyTurnBack()
        guard !isReleased, !state.withLock({ $0.isRelaying }) else { return }
        isReleased = true
        if let channel {
            self.channel = nil
            session.freeShellChannel(channel, limitSeconds: closeLimitSeconds)
        }
        session.releaseShell()
    }
}
