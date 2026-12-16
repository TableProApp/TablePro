import CLibSSH2
import Foundation
import os
import TableProSSHTransport

// What a shell's channel needs of the session beside the tunnels' (core ADR 0144). libssh2 is not thread safe per
// session, so every call goes through the pump, as theirs do.
extension LibSSH2SharedSession {
    enum RequestOutcome: Equatable {
        case granted
        case refused
        case sessionEnded
    }

    private static let requestPollMs: Int32 = 100
    private static let replyLimitSeconds: TimeInterval = 30
    // A server that closed the channel instead of answering has sent what it had to say by then.
    private static let closedChannelGraceSeconds: TimeInterval = 1

    // Blocks like `openChannel`.
    func openSessionChannel(deadline: ConnectionDeadline, isActive: @escaping () -> Bool) -> ChannelOpenOutcome {
        let turn = SSHSendTurn(pump: pump)
        let opener = LibSSH2SessionChannelOpener(session: session, pump: pump, turn: turn)
        return openChannel(with: PendingAwareOpener(base: opener, turn: turn), deadline: deadline, isActive: isActive)
    }

    func ask(on channel: OpaquePointer, _ attempt: () -> Int32) -> RequestOutcome {
        while replyTurn.wait(timeout: .now() + .milliseconds(Int(Self.requestPollMs))) == .timedOut {
            guard isRunning else { return .sessionEnded }
        }
        defer { replyTurn.signal() }
        return request(on: channel, attempt)
    }

    // Blocks until libssh2 is done with the request. It keeps the request's packet in the channel and lets nothing else
    // send on the session until a packet it started is out, so a caller that stops waiting leaves this running.
    func request(on channel: OpaquePointer, _ attempt: () -> Int32) -> RequestOutcome {
        let turn = SSHSendTurn(pump: pump)
        defer { turn.end() }
        var limit = Date().addingTimeInterval(Self.replyLimitSeconds)
        var sawClose = false
        while isRunning {
            let (code, directions, closed) = pump.perform { () -> (Int32, RelayDirections, Bool) in
                let code = attempt()
                let directions = RelayDirections(libssh2BlockDirections: libssh2_session_block_directions(session))
                return (code, directions, libssh2_channel_eof(channel) != 0)
            }
            if code == 0 { return .granted }
            if Self.isTransportFailure(code) {
                markDead()
                return .sessionEnded
            }
            guard code == LIBSSH2_ERROR_EAGAIN else { return .refused }
            if closed, !sawClose {
                sawClose = true
                limit = min(limit, Date().addingTimeInterval(Self.closedChannelGraceSeconds))
            }
            let sends = directions.contains(.outbound)
            turn.waitsToSend(sends)
            if !sends, Date() >= limit { return .refused }
            _ = pollReady(fd: socketFD, directions: directions, timeoutMs: Self.requestPollMs)
        }
        return .sessionEnded
    }

    // sshd answers a close only once the shell's process has ended, and a program that ignores the hangup can take
    // hours. Such a channel goes with the session's own free, and the tunnels on the session keep running.
    func freeShellChannel(_ channel: OpaquePointer, limitSeconds: TimeInterval) {
        defer { channels.leave() }
        guard isRunning else { return }
        let outcome = LibSSH2ChannelFree.run(
            channel: channel,
            session: session,
            pump: pump,
            transportFD: socketFD,
            deadline: Date().addingTimeInterval(limitSeconds),
            isActive: { [weak self] in self?.isRunning ?? false }
        )
        guard outcome == .timedOut else { return }
        let sends = pump.perform {
            RelayDirections(libssh2BlockDirections: libssh2_session_block_directions(session)).contains(.outbound)
        }
        if sends {
            markDead()
        } else {
            Self.logger.info("A shell's program outlived its channel (\(self.label, privacy: .public))")
        }
    }
}

private struct LibSSH2SessionChannelOpener: SSHForwardChannelOpening {
    // libssh2's default: far more than a terminal has waiting, and what one that stopped drawing can pile up here.
    private static let receiveWindowBytes: UInt32 = 2 * 1_024 * 1_024

    let session: OpaquePointer
    let pump: SSHSessionPump
    let turn: SSHSendTurn

    func attemptOpen() -> SSHForwardChannelAttempt {
        let attempt = pump.perform { () -> SSHForwardChannelAttempt in
            if let channel = libssh2_channel_open_ex(
                session, "session", 7, Self.receiveWindowBytes, SSHForwardChannelRequest.maximumPacketBytes, nil, 0
            ) {
                return .opened(channel)
            }
            let code = libssh2_session_last_errno(session)
            guard code == LIBSSH2_ERROR_EAGAIN else {
                return .failed(code: code, message: LibSSH2ForwardChannel.lastErrorMessage(session: session))
            }
            return .wouldBlock(RelayDirections(libssh2BlockDirections: libssh2_session_block_directions(session)))
        }
        if case .wouldBlock(let directions) = attempt {
            turn.waitsToSend(directions.contains(.outbound))
        } else {
            turn.end()
        }
        return attempt
    }
}

// A shell's channel ends with the server's CLOSE, not its end of file: sshd can send the exit status after the EOF.
// Called only on the pump's queue.
final class LibSSH2ShellChannelIO: SSHChannelIO, @unchecked Sendable {
    private let base: LibSSH2ChannelIO
    private let onEOF: @Sendable () -> Void
    private var sawEOF = false
    private(set) var sawClose = false

    var channel: OpaquePointer { base.channel }

    init(channel: OpaquePointer, session: OpaquePointer, onEOF: @escaping @Sendable () -> Void) {
        base = LibSSH2ChannelIO(channel: channel, session: session)
        self.onEOF = onEOF
    }

    func read(into buffer: UnsafeMutablePointer<CChar>, count: Int) -> ChannelReadResult {
        if !sawEOF {
            let result = base.read(into: buffer, count: count)
            guard result == .closed, libssh2_channel_eof(base.channel) != 0 else { return result }
            sawEOF = true
            onEOF()
        }
        let code = libssh2_channel_wait_closed(base.channel)
        guard code == 0 else { return LibSSH2ChannelIO.readResult(Int(code)) }
        sawClose = true
        return .closed
    }

    func write(_ buffer: UnsafePointer<CChar>, count: Int) -> ChannelWriteResult {
        base.write(buffer, count: count)
    }

    func blockDirections() -> RelayDirections {
        base.blockDirections()
    }

    // Nothing follows the EOF but the CLOSE, which libssh2 has no call to ask about without reading the transport.
    func hasQueuedInput() -> Bool {
        !sawEOF && base.hasQueuedInput()
    }

    func hasSendWindow() -> Bool {
        base.hasSendWindow()
    }
}
