import AppKit
import Foundation
import os
import TableProFFI
import TableProTLSClientIdentity

// What a terminal tab's view hears from its session, on the main actor.
@MainActor
protocol TerminalTabSessionObserver: AnyObject {
    func terminalSessionNeedsRedraw(_ session: TerminalTabSession)
    func terminalSessionDidChangeState(_ session: TerminalTabSession)
    func terminalSessionDidRing(_ session: TerminalTabSession)
}

// Hops each wake to the main actor once, however many come before it drains. Made before the open, since a wake can
// arrive before openTerminal returns, so the owner drains once it attaches.
final class TerminalWake: TerminalListener, @unchecked Sendable {
    private struct State {
        var drain: (@MainActor () -> Void)?
        var scheduled = false
    }

    private let state = OSAllocatedUnfairLock(initialState: State())

    func eventsPending() {
        let schedule = state.withLock { state -> Bool in
            guard state.drain != nil, !state.scheduled else { return false }
            state.scheduled = true
            return true
        }
        guard schedule else { return }
        Task { @MainActor [weak self] in
            self?.fire()
        }
    }

    @MainActor
    func attach(_ drain: @escaping @MainActor () -> Void) {
        state.withLock { $0.drain = drain }
        drain()
    }

    @MainActor
    func detach() {
        state.withLock { $0.drain = nil }
    }

    @MainActor
    private func fire() {
        let drain = state.withLock { state -> (@MainActor () -> Void)? in
            state.scheduled = false
            return state.drain
        }
        drain?()
    }
}

// One terminal tab's program: the login shell or a connection's own client. The tab's view comes and goes with tab
// switches; this outlives it, and a Reopen puts a new program in the same tab.
@MainActor
final class TerminalTabSession {
    enum Kind: Equatable {
        case shell
        // The database the window showed at the open, which a Reopen opens again.
        case client(TerminalCLIRegistry.Client, connectionId: UUID, database: String)

        var client: TerminalCLIRegistry.Client? {
            guard case .client(let client, _, _) = self else { return nil }
            return client
        }

        var connectionId: UUID? {
            guard case .client(_, let id, _) = self else { return nil }
            return id
        }
    }

    enum State: Equatable {
        case running
        case exited(code: Int32?, signal: Int32?)
    }

    // Why the app ended a client the user did not close.
    enum EndCause: Equatable {
        case disconnect
        case relayClosed
    }

    let tabId: UUID
    let kind: Kind
    private(set) var core: TerminalSession
    private(set) var state: State = .running
    // The OSC title, or the client's name until the program sets one.
    private(set) var title: String
    private(set) var workingDirectory: String?
    // Moves when a Reopen replaces the program, so a view opens a reader on the new one.
    private(set) var revision = 0
    // Set when the connection, or the relay the client dials, closed under the client.
    private(set) var endCause: EndCause?
    // The client dials the relay the app holds for its connection's tunnel or proxy.
    private(set) var relayed: Bool
    weak var observer: TerminalTabSessionObserver?
    var onTitleChange: ((String) -> Void)?

    private var wake: TerminalWake
    private var trustAnchors: SystemTrustAnchorFile?

    init(
        tabId: UUID,
        kind: Kind,
        core: TerminalSession,
        wake: TerminalWake,
        trustAnchors: SystemTrustAnchorFile? = nil,
        relayed: Bool = false
    ) {
        self.tabId = tabId
        self.kind = kind
        self.core = core
        self.wake = wake
        self.trustAnchors = trustAnchors
        self.relayed = relayed
        title = kind.client?.name ?? String(localized: "Terminal")
        attach()
    }

    var isRunning: Bool {
        state == .running
    }

    // A Reopen: the old program is gone, so its view's reader goes with it.
    func replace(core: TerminalSession, wake: TerminalWake, trustAnchors: SystemTrustAnchorFile?, relayed: Bool = false) {
        self.wake.detach()
        self.core.close()
        releaseTrustAnchors()
        self.core = core
        self.wake = wake
        self.trustAnchors = trustAnchors
        self.relayed = relayed
        state = .running
        endCause = nil
        title = kind.client?.name ?? String(localized: "Terminal")
        onTitleChange?(title)
        revision &+= 1
        attach()
        observer?.terminalSessionDidChangeState(self)
    }

    func close() {
        core.close()
    }

    // The connection or its relay closed: the client loses its server, so it ends with it, before a reconnect of its
    // own could dial a port the relay no longer holds.
    func end(because cause: EndCause) {
        guard isRunning else { return }
        endCause = cause
        core.close()
    }

    // The tab is gone: nothing reads this session again.
    func end() {
        wake.detach()
        onTitleChange = nil
        observer = nil
        core.close()
        releaseTrustAnchors()
    }

    func drain() {
        for event in core.drainEvents() {
            switch event {
            case .redraw:
                observer?.terminalSessionNeedsRedraw(self)
            case .titleChanged(let title):
                let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
                self.title = trimmed.isEmpty ? (kind.client?.name ?? String(localized: "Terminal")) : trimmed
                onTitleChange?(self.title)
            case .workingDirectory(let uri):
                workingDirectory = Self.path(fromWorkingDirectory: uri)
            case .bell:
                observer?.terminalSessionDidRing(self)
            case .exited(let code, let signal):
                state = .exited(code: code, signal: signal)
                releaseTrustAnchors()
                observer?.terminalSessionNeedsRedraw(self)
                observer?.terminalSessionDidChangeState(self)
            }
        }
    }

    // OSC 7 sends a file URL, OSC 9 and OSC 1337 a bare path.
    nonisolated static func path(fromWorkingDirectory uri: String) -> String? {
        if let url = URL(string: uri), url.isFileURL {
            return url.path
        }
        return uri.hasPrefix("/") ? uri : nil
    }

    private func attach() {
        wake.attach { [weak self] in
            self?.drain()
        }
    }

    private func releaseTrustAnchors() {
        trustAnchors?.remove()
        trustAnchors = nil
    }
}
