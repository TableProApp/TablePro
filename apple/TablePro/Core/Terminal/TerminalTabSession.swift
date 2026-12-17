import AppKit
import Foundation
import os
import TableProCoreTypes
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

    // The first drain waits for the next turn, when the owner has put the session in its tab: a notification raised
    // during the launch finds no tab before that.
    @MainActor
    func attach(_ drain: @escaping @MainActor () -> Void) {
        state.withLock { $0.drain = drain }
        eventsPending()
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
        // The file it ran, which a Reopen runs again, or nil for its prompt.
        case client(TerminalCLIRegistry.Client, connectionId: UUID, database: String, script: TerminalCliScript? = nil)

        var client: TerminalCLIRegistry.Client? {
            guard case .client(let client, _, _, _) = self else { return nil }
            return client
        }

        var connectionId: UUID? {
            guard case .client(_, let id, _, _) = self else { return nil }
            return id
        }

        var script: TerminalCliScript? {
            guard case .client(_, _, _, let script) = self else { return nil }
            return script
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
    // The tab's view has the keyboard in the key window, as it last said. A program's clipboard write needs it.
    private(set) var hasKeyboardFocus = false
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
    private let notifier: TerminalNotifier

    init(
        tabId: UUID,
        kind: Kind,
        core: TerminalSession,
        wake: TerminalWake,
        trustAnchors: SystemTrustAnchorFile? = nil,
        relayed: Bool = false,
        notifier: TerminalNotifier = .shared
    ) {
        self.tabId = tabId
        self.kind = kind
        self.core = core
        self.wake = wake
        self.trustAnchors = trustAnchors
        self.relayed = relayed
        self.notifier = notifier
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
        notifier.withdraw(tabId: tabId)
        title = kind.client?.name ?? String(localized: "Terminal")
        onTitleChange?(title)
        revision &+= 1
        attach()
        // The view kept the keyboard through the Reopen, so the new program hears it has focus.
        if hasKeyboardFocus {
            _ = core.focus(gained: true)
        }
        observer?.terminalSessionDidChangeState(self)
    }

    func reportFocus(_ focused: Bool) {
        hasKeyboardFocus = focused
        _ = core.focus(gained: focused)
        if focused {
            notifier.withdraw(tabId: tabId)
        }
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
        notifier.withdraw(tabId: tabId)
    }

    func drain() {
        for event in core.drainEvents() {
            handle(event)
        }
    }

    func handle(_ event: TerminalEvent) {
        switch event {
        case .redraw:
            observer?.terminalSessionNeedsRedraw(self)
        case .titleChanged(let title):
            let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
            self.title = trimmed.isEmpty ? (kind.client?.name ?? String(localized: "Terminal")) : trimmed
            onTitleChange?(self.title)
        case .workingDirectory:
            // Read when a new tab opens from this one, through the core's check that the folder is on this Mac.
            break
        case .bell:
            observer?.terminalSessionDidRing(self)
        case .clipboardWrite(let text, let primary):
            // The core took the write with the focus; the tab may have lost it since.
            guard !primary, hasKeyboardFocus else { return }
            ClipboardService.shared.writeText(text)
        case .notification(let title, let body):
            notifier.notify(tabId: tabId, tabTitle: self.title, title: title, body: body)
        case .exited(let code, let signal):
            state = .exited(code: code, signal: signal)
            releaseTrustAnchors()
            observer?.terminalSessionNeedsRedraw(self)
            observer?.terminalSessionDidChangeState(self)
        }
    }

    // Where a new shell opened from this tab starts: nil unless the program reported a folder on this Mac that exists.
    func startingDirectoryForNewTab() async -> String? {
        let core = core
        return await Self.answered { core.localWorkingDirectory() }
    }

    // A folder on a network volume that stopped answering holds its check for minutes, so the shell starts at home
    // rather than wait.
    nonisolated static func answered(
        within limit: DispatchTimeInterval = .seconds(1), by lookup: @escaping @Sendable () -> String?
    ) async -> String? {
        let answer = try? await runCancellableBlocking(on: .global(qos: .userInitiated), deadline: limit, work: lookup)
        return answer ?? nil
    }

    // The shell marks its prompts (OSC 133) and its primary screen shows. An ended program's screen is replaced by the
    // exit pane, though the core keeps its marks.
    var hasPromptMarks: Bool {
        isRunning && core.hasPromptMarks()
    }

    func jumpToPrompt(by count: Int32) {
        guard hasPromptMarks else { return }
        try? core.scroll(target: .prompt(count: count))
    }

    func selectLastCommandOutput() {
        guard hasPromptMarks else { return }
        _ = try? core.selectLastOutput()
    }

    private func attach() {
        // macOS has no primary selection.
        core.acceptClipboardWrites(primary: false)
        wake.attach { [weak self] in
            self?.drain()
        }
    }

    private func releaseTrustAnchors() {
        trustAnchors?.remove()
        trustAnchors = nil
    }
}
