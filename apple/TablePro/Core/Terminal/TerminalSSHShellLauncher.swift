import AppKit
import Darwin
import Foundation
import os
import TableProFFI
import TableProUIModels

// Why a shell on the SSH server did not open.
enum TerminalSSHShellFailure: Error, Equatable {
    case shell(SSHShellError)
    case readOnly
    case failed(String)
}

// Opens a shell on the SSH server of a connection's tunnel, over the session the tunnel signed in with (core ADR 0144).
// Safe Mode is asked before anything reaches the server, again right before the shell starts, and once more before its
// terminal goes to a tab.
@MainActor
struct TerminalSSHShellLauncher {
    struct Dependencies {
        var channel: (UUID) async throws -> any SSHShellChannel
        var authorize: (OperationRequest) async -> OperationDecision
        var safeModeLevel: @MainActor (UUID) -> SafeModeLevel
        var open: (TerminalAppShell, TerminalAppShellOpen, TerminalWake, CancelToken?) async throws -> TerminalSession = {
            try await $0.openTerminal(open: $1, listener: $2, cancel: $3)
        }
        var discard: @MainActor (TerminalSession) -> Void = { TerminalSessions.shared.discard($0) }

        static func live(gate: any ExecutionGate) -> Dependencies {
            Dependencies(
                channel: { try await SSHTunnelManager.shared.makeShell(connectionId: $0) },
                authorize: { await gate.authorize($0) },
                safeModeLevel: { ExecutionGateProvider.effectiveSafeModeLevel(for: $0) }
            )
        }
    }

    struct Launch {
        let server: String
        let session: TerminalSession
        let wake: TerminalWake
        let connectionLost: @Sendable () -> Bool
    }

    static var title: String { String(localized: "Open SSH Shell") }

    private static let logger = Logger(subsystem: "com.TablePro", category: "Terminal")
    static let watchInterval: Duration = .milliseconds(50)

    let dependencies: Dependencies

    func launch(
        connection: DatabaseConnection,
        size: TerminalSize,
        appearance: NSAppearance,
        cancelToken: @MainActor () -> CancelToken? = { CancelToken() },
        stillWanted: @escaping @MainActor () -> Bool = { true }
    ) async throws -> Launch {
        // sshd runs the account's startup files as soon as it is asked, so a size the terminal refuses never gets there.
        guard size.cols > 0, size.rows > 0 else { throw Self.failure(SSHShellError.emptySize) }
        let gate = TerminalSafeModeGate(decide: dependencies.authorize, level: dependencies.safeModeLevel)
        do {
            var level = try await gate.authorize(Self.title, on: connection)
            guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
            let channel = try await dependencies.channel(connection.id)
            let terminal: (session: TerminalSession, wake: TerminalWake)
            let end = ShellEndRecord()
            do {
                let timeout = connection.connectTimeoutSeconds
                let shellSize = Self.shellSize(size)
                try await whileWanted(stillWanted) {
                    try await channel.openTerminal(size: shellSize, deadline: ConnectionDeadline(configuredSeconds: timeout))
                }
                level = try await gate.reconfirm(level, Self.title, on: connection, stillWanted: stillWanted)
                guard stillWanted(), let token = cancelToken(), !token.isCancelled() else {
                    throw TerminalLaunchFailure.cancelled
                }
                let shell = try TerminalAppShell(device: ShellDevice(channel: channel))
                try await whileWanted(stillWanted) {
                    try await channel.start(deadline: ConnectionDeadline(configuredSeconds: timeout))
                }
                guard let descriptor = shell.takeDescriptor() else { throw TerminalLaunchFailure.cancelled }
                channel.relay(descriptor: descriptor) { ended in
                    end.record(ended)
                    shell.exited(exitCode: ended.code, exitSignal: ended.signal)
                }
                let wake = TerminalWake()
                let session = try await dependencies.open(shell, Self.open(size: size, appearance: appearance), wake, token)
                terminal = (session, wake)
            } catch {
                channel.close()
                throw error
            }
            do {
                guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
                _ = try await gate.reconfirm(level, Self.title, on: connection, stillWanted: stillWanted)
            } catch {
                dependencies.discard(terminal.session)
                throw error
            }
            return Launch(
                server: channel.destination,
                session: terminal.session,
                wake: terminal.wake,
                connectionLost: { end.connectionLost }
            )
        } catch {
            throw Self.failure(error)
        }
    }

    // A withdrawn launch leaves the server's answer behind at once; the caller's close sees the channel off.
    private func whileWanted(
        _ stillWanted: @escaping @MainActor () -> Bool, _ body: @escaping @Sendable () async throws -> Void
    ) async throws {
        let asking = Task { try await body() }
        let watch = Task { @MainActor in
            while !Task.isCancelled {
                guard stillWanted() else {
                    asking.cancel()
                    return
                }
                try? await Task.sleep(for: Self.watchInterval)
            }
        }
        defer { watch.cancel() }
        try await asking.value
        guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
    }

    static func shellSize(_ size: TerminalSize) -> SSHShellSize {
        SSHShellSize(
            cols: size.cols,
            rows: size.rows,
            pixelWidth: UInt16(clamping: UInt64(size.cols) * UInt64(size.cellWidthPx)),
            pixelHeight: UInt16(clamping: UInt64(size.rows) * UInt64(size.cellHeightPx))
        )
    }

    private static func open(size: TerminalSize, appearance: NSAppearance) -> TerminalAppShellOpen {
        TerminalAppShellOpen(
            size: size,
            scrollbackLines: TerminalPreferences.scrollbackLines,
            theme: TerminalPalette.current(for: appearance).theme,
            optionAsAlt: TerminalPreferences.optionAsAlt()
        )
    }

    static func failure(_ error: any Error) -> TerminalLaunchFailure {
        switch error {
        case TerminalLaunchFailure.denied(_, readOnly: true):
            return .sshShell(.readOnly)
        case let failure as TerminalLaunchFailure:
            return failure
        case let error as SSHShellError:
            logger.error("An SSH shell did not open: \(error.publicLogShape, privacy: .public)")
            return .sshShell(.shell(error))
        case is CancellationError, CoreError.Cancelled:
            return .cancelled
        case CoreError.Failed(let info):
            logger.error("An SSH shell did not open: \(info.code, privacy: .public)")
            return .sshShell(.failed(info.message))
        default:
            return .sshShell(.failed(error.localizedDescription))
        }
    }
}

// The core calls it on the thread that resized or closed the terminal.
private final class ShellDevice: TerminalAppShellDevice {
    private let channel: any SSHShellChannel

    init(channel: any SSHShellChannel) {
        self.channel = channel
    }

    func resize(cols: UInt16, rows: UInt16, pixelWidth: UInt16, pixelHeight: UInt16) {
        channel.resize(SSHShellSize(cols: cols, rows: rows, pixelWidth: pixelWidth, pixelHeight: pixelHeight))
    }

    func close() {
        channel.close()
    }
}

// Recorded before the core hears of the exit, so the tab reads it as the exit arrives.
private final class ShellEndRecord: Sendable {
    private let end = OSAllocatedUnfairLock<SSHShellEnd?>(initialState: nil)

    var connectionLost: Bool {
        end.withLock { $0?.connectionLost ?? false }
    }

    func record(_ ended: SSHShellEnd) {
        end.withLock { $0 = ended }
    }
}

extension TerminalLaunchFailure {
    static func presentation(ofShell failure: TerminalSSHShellFailure) -> ErrorPresentation {
        let title = String(localized: "Couldn't Open the SSH Shell")
        switch failure {
        case .readOnly:
            return ErrorPresentation(
                title: title,
                message: String(localized: "Safe Mode is set to Read-Only for this connection, and a shell on its SSH server can change data."),
                actions: [.changeSafeMode]
            )
        case .failed(let message):
            return ErrorPresentation(title: title, message: message, actions: [.retry])
        case .shell(.noTunnel):
            return ErrorPresentation(
                title: title,
                message: String(localized: "The connection's SSH tunnel is not open. The shell runs over it."),
                actions: [.retry]
            )
        case .shell(.terminalRefused):
            return ErrorPresentation(
                title: title,
                message: String(localized: "The SSH server does not give this account a terminal."),
                actions: [.retry]
            )
        case .shell(.shellRefused):
            return ErrorPresentation(
                title: title,
                message: String(localized: "The SSH server does not let this account open a shell."),
                actions: [.retry]
            )
        case .shell(.connectionLost):
            return ErrorPresentation(
                title: title,
                message: String(localized: "The SSH connection closed before the shell opened."),
                actions: [.retry]
            )
        case .shell(.timedOut):
            return ErrorPresentation(
                title: title,
                message: String(localized: "The SSH server did not answer in time."),
                actions: [.retry]
            )
        case .shell(.emptySize):
            return ErrorPresentation(
                title: title, message: String(localized: "The window has no room for a terminal."), actions: [.retry]
            )
        }
    }
}
