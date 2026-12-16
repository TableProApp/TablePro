import Foundation

struct SSHShellSize: Equatable, Sendable {
    let cols: UInt16
    let rows: UInt16
    let pixelWidth: UInt16
    let pixelHeight: UInt16
}

struct SSHShellEnd: Equatable, Sendable {
    // Nil when the server reported none.
    let code: Int32?
    let signal: Int32?
    // The SSH session went away under a shell that had not ended by itself.
    let connectionLost: Bool
}

enum SSHShellError: Error, Equatable {
    case noTunnel
    case emptySize
    case terminalRefused
    case shellRefused
    case connectionLost
    case timedOut
}

// A login shell on an SSH server (core ADR 0144). Nothing runs there before `start`.
protocol SSHShellChannel: AnyObject, Sendable {
    var destination: String { get }

    // The channel and the server's terminal for it.
    func openTerminal(size: SSHShellSize, deadline: ConnectionDeadline) async throws
    // Asks `isApproved` once nothing is left to wait for but the server, and on a no starts nothing and returns false.
    func start(deadline: ConnectionDeadline, isApproved: @escaping @MainActor @Sendable () -> Bool) async throws -> Bool
    // Takes ownership of `descriptor`. `onEnd` runs once, off the main thread.
    func relay(descriptor: Int32, onEnd: @escaping @Sendable (SSHShellEnd) -> Void)
    // The newest size wins. Returns at once, as `close` does.
    func resize(_ size: SSHShellSize)
    // A wait above ends with a CancellationError.
    func close()
}
