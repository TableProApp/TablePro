import AppKit
import Combine
import TableProFFI
import TableProUIModels

// A shell on the SSH server of a connection whose database is down, where restarting that database is often the point.
// The workspace has no tabs then, so its unavailable pane holds the shell, until it is closed or the database connects
// and the shell moves to a tab.
@MainActor
final class ServerShell: ObservableObject {
    @Published private(set) var session: TerminalTabSession?
    @Published private(set) var isOpening = false

    private var launch: Task<Void, Never>?
    private var openingTabId: UUID?
    private var openAgain: (@MainActor () -> Void)?
    private var connectionName = ""
    private var isAskingToClose = false
    private weak var window: NSWindow?
    private let dependencies: @MainActor (DatabaseConnection) -> TerminalSSHShellLauncher.Dependencies
    private let isTerminalAvailable: @MainActor () -> Bool

    init(
        dependencies: @escaping @MainActor (DatabaseConnection) -> TerminalSSHShellLauncher.Dependencies = ServerShell.liveDependencies,
        isTerminalAvailable: @escaping @MainActor () -> Bool = { AppModuleSettings.shared.isEnabled(.terminal) }
    ) {
        self.dependencies = dependencies
        self.isTerminalAvailable = isTerminalAvailable
    }

    // As a tab's shell, but signing in on its own: the connection has no tunnel while its database is down.
    static func liveDependencies(for connection: DatabaseConnection) -> TerminalSSHShellLauncher.Dependencies {
        var dependencies = TerminalSSHShellLauncher.Dependencies.live(gate: ExecutionGateProvider.shared)
        dependencies.channel = { _ in try await DatabaseManager.shared.openServerShell(for: connection) }
        return dependencies
    }

    var isShown: Bool {
        session != nil || isOpening
    }

    // Only over an SSH tunnel, and never after the user kept the connection from signing in with this Mac's credentials.
    static func isOffered(for reason: ConnectionUnavailableReason, on connection: DatabaseConnection) -> Bool {
        if case .declined = reason { return false }
        return connection.activeTunnelKind == .ssh
    }

    // `onOpen` is called once the shell is there, since its database may have connected while it opened. A shell that
    // ended opens again in its place. `again` is this same call, made for a Reopen or Try Again with the connection as it
    // is by then, since the user may have edited it.
    func open(
        on connection: DatabaseConnection,
        in window: NSWindow?,
        again: @escaping @MainActor () -> Void,
        onOpen: @escaping @MainActor () -> Void
    ) {
        guard isTerminalAvailable(), !isOpening, session?.isRunning != true else { return }
        let tabId = session?.tabId ?? UUID()
        let opening = TerminalOpening(title: TerminalOpening.sshShellTitle) { [weak self] in
            self?.launchEnded()
        }
        guard let ticket = TerminalSessions.shared.beginLaunch(
            connectionId: connection.id, tabId: tabId, isSSHShell: true, standsAlone: true, opening: opening
        ) else { return }
        openingTabId = tabId
        isOpening = true
        openAgain = again
        connectionName = connection.name
        self.window = window
        session?.opening = opening

        let (size, appearance) = TerminalLaunch.geometry(in: window)
        let launcher = TerminalSSHShellLauncher(dependencies: dependencies(connection))
        let isAvailable = isTerminalAvailable
        let stillWanted: @MainActor () -> Bool = {
            isAvailable() && TerminalSessions.shared.isLaunchCurrent(ticket)
        }
        launch = Task { [weak self] in
            defer { TerminalSessions.shared.finishLaunch(ticket) }
            do {
                let launch = try await launcher.launch(
                    connection: connection, size: size, appearance: appearance,
                    cancelToken: { TerminalSessions.shared.cancelToken(for: ticket) }, stillWanted: stillWanted
                )
                guard stillWanted(), let self else {
                    TerminalSessions.shared.discard(launch.session)
                    return
                }
                self.show(launch, tabId: tabId, connectionId: connection.id)
                // Before `onOpen`, which may take the shell for a tab, and only a launch that ended lets it go.
                TerminalSessions.shared.finishLaunch(ticket)
                onOpen()
            } catch {
                guard stillWanted() else { return }
                self?.present(TerminalSSHShellLauncher.failure(error), on: connection, in: window, retry: again)
            }
        }
    }

    func reopen() {
        openAgain?()
    }

    func cancelOpening() {
        guard let openingTabId else { return }
        TerminalSessions.shared.cancelLaunch(tabId: openingTabId)
    }

    // What closing it, its connection or its window, or quitting, would cut short, as a tab's shell is.
    var runningWork: RunningWork? {
        guard let session, session.isAtWork else { return nil }
        return RunningWork(
            kind: .sshShell,
            subject: session.title,
            connectionName: connectionName,
            connectionIds: Set([session.kind.connectionId].compactMap { $0 }),
            cancel: { [weak self] in self?.close() }
        )
    }

    // Close Shell. A running shell asks first, as closing its tab does.
    func closeByUser(
        confirm: @MainActor (RunningWorkPrompt, NSWindow?) async -> Bool = { await RunningWorkApproval.confirm($0, window: $1) }
    ) async {
        let asked = session
        if let prompt = RunningWorkPrompt.make(action: .close, work: [runningWork].compactMap { $0 }) {
            guard !isAskingToClose else { return }
            isAskingToClose = true
            defer { isAskingToClose = false }
            // The database may connect while the question is up, and the shell is a tab's by then.
            guard await confirm(prompt, window), session === asked else { return }
        }
        close()
    }

    func close() {
        cancelOpening()
        guard let session else { return }
        self.session = nil
        TerminalSessions.shared.end(tabId: session.tabId)
    }

    // The database is back and the workspace shows its tabs again, so a running shell becomes one of them. From then on
    // it ends with the connection, as any shell opened from a tab does.
    func takeForTab() -> TerminalTabSession? {
        guard let session, !isOpening else { return nil }
        guard session.isRunning else {
            close()
            return nil
        }
        self.session = nil
        session.standsAlone = false
        return session
    }

    private func show(_ launch: TerminalSSHShellLauncher.Launch, tabId: UUID, connectionId: UUID) {
        let kind = TerminalTabSession.Kind.sshShell(connectionId: connectionId, server: launch.server)
        if let session {
            session.replace(
                core: launch.session, wake: launch.wake, trustAnchors: nil, kind: kind, connectionLost: launch.connectionLost
            )
            return
        }
        let opened = TerminalTabSession(
            tabId: tabId, kind: kind, core: launch.session, wake: launch.wake, connectionLost: launch.connectionLost
        )
        opened.standsAlone = true
        TerminalSessions.shared.register(opened)
        session = opened
    }

    // Landed, failed or withdrawn. A withdrawn sign-in stops at once rather than at its deadline.
    private func launchEnded() {
        launch?.cancel()
        launch = nil
        openingTabId = nil
        isOpening = false
        session?.opening = nil
    }

    private func present(
        _ failure: TerminalLaunchFailure,
        on connection: DatabaseConnection,
        in window: NSWindow?,
        retry: @escaping @MainActor () -> Void
    ) {
        guard let presentation = failure.presentation(for: nil) else { return }
        AlertHelper.showError(Self.offeringSettings(presentation), window: window) { action in
            switch action {
            case .changeSafeMode:
                // No tabs, so no toolbar menu to open: the level is on the connection's own page.
                WindowOpener.shared.openConnectionForm(editing: connection.id, facet: .named(.safeMode))
            default:
                RecoveryActionPerformer.perform(action, connection: connection, retry: retry)
            }
        }
    }

    // A sign-in the server refused is fixed in the connection's SSH settings.
    static func offeringSettings(_ presentation: ErrorPresentation) -> ErrorPresentation {
        guard presentation.actions == [.retry] else { return presentation }
        return ErrorPresentation(
            title: presentation.title,
            message: presentation.message,
            recoverySuggestion: presentation.recoverySuggestion,
            details: presentation.details,
            actions: [.retry, .editConnection]
        )
    }
}
