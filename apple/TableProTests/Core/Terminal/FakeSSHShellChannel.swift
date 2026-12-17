import AppKit
import Darwin
import Foundation
import os
@testable import TablePro
import TableProFFI

// A shell on an SSH server the test plays, with the order of what the launcher asked of it.
final class FakeSSHShellChannel: SSHShellChannel {
    private struct State {
        var calls: [String] = []
        var isClosed = false
        var onEnd: (@Sendable (SSHShellEnd) -> Void)?
        var descriptor: Int32 = -1
        var refusal: SSHShellError?
    }

    private let state = OSAllocatedUnfairLock(initialState: State())
    let destination = "deploy@bastion"
    // Runs as the server gives the terminal, before the launcher asks Safe Mode again.
    let onTerminal: @Sendable () async -> Void
    // Runs while the shell waits its turn to start, before it asks whether it still may.
    let onTurn: @Sendable () async -> Void

    init(
        refusing refusal: SSHShellError? = nil,
        onTerminal: @escaping @Sendable () async -> Void = {},
        onTurn: @escaping @Sendable () async -> Void = {}
    ) {
        self.onTerminal = onTerminal
        self.onTurn = onTurn
        state.withLock { $0.refusal = refusal }
    }

    var calls: [String] { state.withLock { $0.calls } }
    var isClosed: Bool { state.withLock { $0.isClosed } }

    func openTerminal(size: SSHShellSize, deadline: ConnectionDeadline) async throws {
        state.withLock { $0.calls.append("terminal \(size.cols)x\(size.rows)") }
        await onTerminal()
    }

    func start(deadline: ConnectionDeadline, isApproved: @escaping @MainActor @Sendable () -> Bool) async throws -> Bool {
        await onTurn()
        guard await isApproved() else {
            state.withLock { $0.calls.append("held") }
            return false
        }
        let refusal = state.withLock { state -> SSHShellError? in
            state.calls.append("start")
            return state.refusal
        }
        if let refusal { throw refusal }
        return true
    }

    func relay(descriptor: Int32, onEnd: @escaping @Sendable (SSHShellEnd) -> Void) {
        state.withLock { state in
            state.calls.append("relay")
            state.descriptor = descriptor
            state.onEnd = onEnd
        }
    }

    func resize(_ size: SSHShellSize) {}

    func end(_ end: SSHShellEnd) {
        let (descriptor, onEnd) = state.withLock { state in
            defer {
                state.descriptor = -1
                state.onEnd = nil
            }
            return (state.descriptor, state.onEnd)
        }
        if descriptor >= 0 { Darwin.close(descriptor) }
        onEnd?(end)
    }

    func close() {
        state.withLock { $0.isClosed = true }
        end(SSHShellEnd(code: nil, signal: nil, connectionLost: false))
    }

    // A terminal on this shell, with no launcher between.
    @MainActor
    func opened() async throws -> TerminalSession {
        let shell = try TerminalAppShell(device: Device(channel: self))
        if let descriptor = shell.takeDescriptor() {
            relay(descriptor: descriptor) { shell.exited(exitCode: $0.code, exitSignal: $0.signal) }
        }
        return try await shell.openTerminal(
            open: TerminalAppShellOpen(
                size: TerminalSize(cols: 80, rows: 24, cellWidthPx: 16, cellHeightPx: 32),
                scrollbackLines: 100,
                theme: TerminalPalette.current(for: NSApp.effectiveAppearance).theme,
                optionAsAlt: .off
            ),
            listener: TerminalWake(),
            cancel: nil
        )
    }

    private final class Device: TerminalAppShellDevice {
        private let channel: FakeSSHShellChannel

        init(channel: FakeSSHShellChannel) {
            self.channel = channel
        }

        func resize(cols: UInt16, rows: UInt16, pixelWidth: UInt16, pixelHeight: UInt16) {}

        func close() {
            channel.close()
        }
    }
}
