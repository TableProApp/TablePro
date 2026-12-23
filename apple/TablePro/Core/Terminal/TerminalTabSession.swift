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

// The find bar of the terminal on screen, as the Edit menu's find commands reach it from anywhere in the window.
@MainActor
protocol TerminalFinding: AnyObject {
    func showFind()
    func stepFind(older: Bool)
    func useSelectionForFind()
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

// One terminal tab's program: the login shell, a connection's own client or a shell on its SSH server. The tab's view comes and goes with tab
// switches; this outlives it, and a Reopen puts a new program in the same tab.
@MainActor
final class TerminalTabSession {
    enum Kind: Equatable {
        case shell
        // The database the window showed at the open, which a Reopen opens again.
        // The file it ran, which a Reopen runs again, or nil for its prompt.
        case client(TerminalCLIRegistry.Client, connectionId: UUID, database: String, script: TerminalCliScript? = nil)
        // `server` is user@host, which names the tab before any title the server sets (core ADR 0144).
        case sshShell(connectionId: UUID, server: String)

        var client: TerminalCLIRegistry.Client? {
            guard case .client(let client, _, _, _) = self else { return nil }
            return client
        }

        var connectionId: UUID? {
            switch self {
            case .shell: return nil
            case .client(_, let id, _, _), .sshShell(let id, _): return id
            }
        }

        func tabTitle(program: String) -> String {
            let program = program.trimmingCharacters(in: .whitespacesAndNewlines)
            switch self {
            case .shell: return program.isEmpty ? String(localized: "Terminal") : program
            case .client(let client, _, _, _): return program.isEmpty ? client.name : program
            case .sshShell(_, let server): return program.isEmpty ? server : "\(server): \(program)"
            }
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

    // Why a program the user did not close ended, when it was not by itself.
    enum EndCause: Equatable {
        case disconnect
        case relayClosed
        case sshConnectionLost
    }

    let tabId: UUID
    private(set) var kind: Kind
    private(set) var core: TerminalSession
    private(set) var state: State = .running
    // The OSC title, or what the tab runs until the program sets one; an SSH shell's always starts with its server.
    private(set) var title: String
    // The tab's view has the keyboard in the key window, as it last said. A program's clipboard write needs it.
    private(set) var hasKeyboardFocus = false
    // Moves when a Reopen replaces the program, so a view opens a reader on the new one.
    private(set) var revision = 0
    // Set when the connection, the relay a client dials, or a shell's SSH session closed under the program.
    private(set) var endCause: EndCause?
    // The client dials the relay the app holds for its connection's tunnel or proxy.
    private(set) var relayed: Bool
    weak var observer: TerminalTabSessionObserver?
    // An SSH shell opened while its connection's database is down, on its own SSH session: no connect or disconnect of
    // the database ends it.
    var standsAlone = false
    // The view's find bar, while the tab is on screen, for the Edit menu's find commands.
    weak var finder: TerminalFinding?
    // What was last searched for, which Find Next looks for again once the bar closed.
    var findTerm = ""
    var onTitleChange: ((String) -> Void)?
    // The folder a local shell last reported it was in, or the shell's name until one does. Nil for a client or an SSH
    // shell, which are the connection's.
    private(set) var place: String?
    var onPlaceChange: (() -> Void)?
    // The Reopen under way. A running program has none to show.
    var opening: TerminalOpening? {
        didSet {
            guard !isRunning else { return }
            observer?.terminalSessionDidChangeState(self)
        }
    }

    private var wake: TerminalWake
    private var trustAnchors: SystemTrustAnchorFile?
    // An SSH shell's, asked once it ended.
    private var connectionLost: () -> Bool
    private let notifier: TerminalNotifier
    private var placeLookup: Task<Void, Never>?

    init(
        tabId: UUID,
        kind: Kind,
        core: TerminalSession,
        wake: TerminalWake,
        trustAnchors: SystemTrustAnchorFile? = nil,
        relayed: Bool = false,
        connectionLost: @escaping () -> Bool = { false },
        notifier: TerminalNotifier = .shared
    ) {
        self.tabId = tabId
        self.kind = kind
        self.core = core
        self.wake = wake
        self.trustAnchors = trustAnchors
        self.relayed = relayed
        self.connectionLost = connectionLost
        self.notifier = notifier
        title = kind.tabTitle(program: "")
        place = kind == .shell ? Self.shellName() : nil
        attach()
    }

    var isRunning: Bool {
        state == .running
    }

    // Closing it now would end something: a command, a script or a statement, not an idle prompt.
    var isAtWork: Bool {
        isRunning && TerminalProgramActivity.isAtWork(kind, pid: pid_t(bitPattern: core.pid()))
    }

    var exitedTitle: String {
        if case .sshShell = kind, endCause != nil { return String(localized: "Connection Lost") }
        return TerminalCLIRegistry.exitedTitle(for: kind.client)
    }

    // A Reopen: the old program is gone, so its view's reader goes with it.
    // An SSH shell can come back on another server, when the connection's tunnel ends at another by now.
    func replace(
        core: TerminalSession,
        wake: TerminalWake,
        trustAnchors: SystemTrustAnchorFile?,
        relayed: Bool = false,
        kind: Kind? = nil,
        connectionLost: @escaping () -> Bool = { false }
    ) {
        self.wake.detach()
        self.core.close()
        releaseTrustAnchors()
        self.core = core
        self.wake = wake
        self.trustAnchors = trustAnchors
        self.relayed = relayed
        self.connectionLost = connectionLost
        self.kind = kind ?? self.kind
        state = .running
        endCause = nil
        opening = nil
        placeLookup?.cancel()
        setPlace(self.kind == .shell ? Self.shellName() : nil)
        notifier.withdraw(tabId: tabId)
        title = self.kind.tabTitle(program: "")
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

    // The connection or its relay closed: the program loses its server, so it ends with it, before a client's own
    // reconnect could dial a port the relay no longer holds.
    func end(because cause: EndCause) {
        guard isRunning else { return }
        endCause = cause
        core.close()
    }

    // The tab is gone: nothing reads this session again.
    func end() {
        wake.detach()
        onTitleChange = nil
        onPlaceChange = nil
        placeLookup?.cancel()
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
            self.title = kind.tabTitle(program: title)
            onTitleChange?(self.title)
        case .workingDirectory:
            followPlace()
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
            if endCause == nil, connectionLost() {
                endCause = .sshConnectionLost
            }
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

    // Only a local shell's folder names its window. One on another machine, as over ssh, is no folder here, so the shell's
    // name comes back.
    private func followPlace() {
        guard kind == .shell else { return }
        placeLookup?.cancel()
        placeLookup = Task { [weak self] in
            let folder = await self?.startingDirectoryForNewTab()
            guard !Task.isCancelled else { return }
            self?.setPlace(Self.placeName(folder: folder, shell: Self.shellName()))
        }
    }

    private func setPlace(_ place: String?) {
        guard self.place != place else { return }
        self.place = place
        onPlaceChange?()
    }

    nonisolated static func placeName(folder: String?, shell: String) -> String {
        folder.map { ($0 as NSString).abbreviatingWithTildeInPath } ?? shell
    }

    // The account's login shell, which is what the core starts.
    nonisolated static func shellName() -> String {
        guard let account = getpwuid(getuid()), let shell = account.pointee.pw_shell else { return "zsh" }
        let name = (String(cString: shell) as NSString).lastPathComponent
        return name.isEmpty ? "zsh" : name
    }

    // The shell marks its prompts (OSC 133) and its primary screen shows. An ended program takes no command, so its
    // prompts lead nowhere, though the core keeps its marks.
    var hasPromptMarks: Bool {
        isRunning && core.hasPromptMarks()
    }

    // The find field holds one line, so a longer selection is looked for by its first line with text.
    var findableSelection: String? {
        core.selectionText()?
            .split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty }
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
