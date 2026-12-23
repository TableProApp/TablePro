import Combine
import Foundation
import TableProFFI

// Every terminal tab's program, by the tab that shows it. Closing the tab ends it; the module going off or the app
// quitting ends them all. A client also ends with its connection, so the registry follows connection status only while
// a client runs or opens, and one that dials a tunnel's relay ends when DatabaseManager closes or rebuilds that relay.
// A shell on the connection's SSH server ends with a disconnect or its own SSH session, never because the database is
// down: restarting it may be what the shell is for (core ADR 0144).
@MainActor
final class TerminalSessions {
    static let shared = TerminalSessions()

    private final class PendingLaunch {
        let owner: UUID?
        let connectionId: UUID?
        let tabId: UUID?
        let isSSHShell: Bool
        let standsAlone: Bool
        let opening: TerminalOpening?
        // One per open the launch makes; the core's open stops on it, its client's --version probe included, so a
        // withdrawn launch starts nothing.
        var tokens: [CancelToken] = []

        init(
            owner: UUID?, connectionId: UUID?, tabId: UUID?, isSSHShell: Bool, standsAlone: Bool, opening: TerminalOpening?
        ) {
            self.owner = owner
            self.connectionId = connectionId
            self.tabId = tabId
            self.isSSHShell = isSSHShell
            self.standsAlone = standsAlone
            self.opening = opening
        }
    }

    private var entries: [UUID: TerminalTabSession] = [:]
    private var closing: Set<pid_t> = []
    // Opens still running: a tab close, a disconnect or the module going off withdraws them and cancels their open,
    // and a result that arrives after is closed at once.
    private var launches: [UUID: PendingLaunch] = [:]
    // Withdrawn launches whose core open was under way: the core can still return a client it started, which goes to
    // discard, so a quit waits for these too. One still at its Safe Mode question has no open to wait for.
    private var withdrawn: Set<UUID> = []
    private var statusChanges: AnyCancellable?
    private let events: AppEvents

    init(events: AppEvents = .shared) {
        self.events = events
    }

    var isEmpty: Bool {
        entries.isEmpty
    }

    var isFollowingConnections: Bool {
        statusChanges != nil
    }

    // Nil while the tab already has a launch running: one at a time, so a second cannot close the first's program.
    // `opening` is what the tab says until the launch ends, and `standsAlone` as on the session.
    func beginLaunch(
        owner: UUID? = nil,
        connectionId: UUID? = nil,
        tabId: UUID? = nil,
        isSSHShell: Bool = false,
        standsAlone: Bool = false,
        opening: TerminalOpening? = nil
    ) -> UUID? {
        if let tabId, launches.values.contains(where: { $0.tabId == tabId }) {
            return nil
        }
        let ticket = UUID()
        launches[ticket] = PendingLaunch(
            owner: owner, connectionId: connectionId, tabId: tabId, isSSHShell: isSSHShell, standsAlone: standsAlone,
            opening: opening
        )
        followConnectionsWhileClientsRun()
        return ticket
    }

    // A token for one open of the launch, cancelled the moment the launch is withdrawn; nil once it is withdrawn or
    // finished.
    func cancelToken(for ticket: UUID) -> CancelToken? {
        guard let launch = launches[ticket] else { return nil }
        let token = CancelToken()
        launch.tokens.append(token)
        return token
    }

    // The window that asked closed, so nothing it started may land after.
    func withdrawLaunches(owner: UUID) {
        withdraw { $0.owner == owner }
    }

    func isLaunchCurrent(_ ticket: UUID) -> Bool {
        launches[ticket] != nil
    }

    func finishLaunch(_ ticket: UUID) {
        let finished = launches.removeValue(forKey: ticket)
        withdrawn.remove(ticket)
        followConnectionsWhileClientsRun()
        finished?.opening?.onEnd()
    }

    func opening(forTab tabId: UUID) -> TerminalOpening? {
        launches.values.first { $0.tabId == tabId }?.opening
    }

    // The tab one window already opened for the same program, while that program still starts.
    func openingTab(owner: UUID, for request: TerminalOpening.Request) -> UUID? {
        launches.values.first { $0.owner == owner && $0.opening?.request == request }?.tabId
    }

    func cancelLaunch(tabId: UUID) {
        withdraw { $0.tabId == tabId }
    }

    // The openings end last, since ending one closes its tab.
    private func withdraw(where matches: (PendingLaunch) -> Bool) {
        var ended: [TerminalOpening] = []
        for (ticket, launch) in launches where matches(launch) {
            launches.removeValue(forKey: ticket)
            if !launch.tokens.isEmpty {
                withdrawn.insert(ticket)
            }
            for token in launch.tokens {
                token.cancel()
            }
            if let opening = launch.opening {
                ended.append(opening)
            }
        }
        followConnectionsWhileClientsRun()
        for opening in ended {
            opening.onEnd()
        }
    }

    // A program no tab will show, such as one an open returned after its launch was withdrawn. It may be in its grace
    // after the hangup, so a quit right after waits for it.
    func discard(_ core: TerminalSession) {
        let pid = pid_t(bitPattern: core.pid())
        core.close()
        closing = closing.filter(Self.isRunning)
        if pid > 0 {
            closing.insert(pid)
        }
    }

    var hasPendingLaunches: Bool {
        !launches.isEmpty
    }

    func register(_ session: TerminalTabSession) {
        if let replaced = entries[session.tabId], replaced !== session {
            retire(replaced)
        }
        entries[session.tabId] = session
        followConnectionsWhileClientsRun()
    }

    func session(forTab tabId: UUID) -> TerminalTabSession? {
        entries[tabId]
    }

    func sessions(forConnection connectionId: UUID) -> [TerminalTabSession] {
        entries.values.filter { $0.kind.connectionId == connectionId }
    }

    func end(tabId: UUID) {
        withdraw { $0.tabId == tabId }
        retire(entries.removeValue(forKey: tabId))
        followConnectionsWhileClientsRun()
    }

    func end(tabIds: [UUID]) {
        for tabId in tabIds {
            end(tabId: tabId)
        }
    }

    // Before the connection's transport goes. The tab stays, showing that its client ended. A connect that failed comes
    // through here too, so a shell opened because the database is down stays.
    func end(connectionId: UUID) {
        withdraw { $0.connectionId == connectionId && !$0.standsAlone }
        for session in sessions(forConnection: connectionId) where !session.standsAlone {
            session.end(because: .disconnect)
        }
    }

    // Before the connection's tunnel or proxy closes or is rebuilt on another port. A client that kept running would
    // redial the old port, which any program on this Mac may hold next. Every client still opening on the connection
    // goes too: it read the old port.
    func endRelayed(connectionId: UUID) {
        withdraw { $0.connectionId == connectionId && !$0.isSSHShell }
        for session in sessions(forConnection: connectionId) where session.relayed {
            session.end(because: .relayClosed)
        }
    }

    // The module went off or the app is quitting. With `closingTabs`, every window drops its terminal tabs too.
    // The core hangs up at once and kills after its grace on a thread that ends with the app, so a quit waits for the
    // programs to go, up to past that grace.
    // Withdrawn opens still running are waited for as well, and whatever they hand to discard.
    func endAllAndWait(limit: Duration = .seconds(3)) async {
        var running = Set(entries.values.map { pid_t(bitPattern: $0.core.pid()) }.filter { $0 > 0 })
        endAll()
        let deadline = ContinuousClock.now + limit
        while ContinuousClock.now < deadline {
            running = running.union(closing).filter(Self.isRunning)
            closing.removeAll()
            guard !running.isEmpty || !withdrawn.isEmpty else { return }
            try? await Task.sleep(for: .milliseconds(50))
        }
    }

    // A tab's program closed with it may still be in its grace, so a quit right after waits for it too.
    private func retire(_ session: TerminalTabSession?) {
        guard let session else { return }
        let pid = pid_t(bitPattern: session.core.pid())
        session.end()
        closing = closing.filter(Self.isRunning)
        if pid > 0 {
            closing.insert(pid)
        }
    }

    nonisolated private static func isRunning(_ pid: pid_t) -> Bool {
        kill(pid, 0) == 0 || errno == EPERM
    }

    func endAll(closingTabs: Bool = false) {
        if closingTabs {
            for coordinator in MainContentCoordinator.activeCoordinators.values {
                coordinator.closeTerminalTabs()
            }
            for workspace in WindowManager.shared.hostedWorkspaces() {
                workspace.serverShell.close()
            }
        }
        let ending = Array(entries.values)
        entries.removeAll()
        withdraw { _ in true }
        followConnectionsWhileClientsRun()
        for session in ending {
            session.end()
        }
    }

    private func followConnectionsWhileClientsRun() {
        let clients = entries.values.contains { $0.kind.connectionId != nil }
            || launches.values.contains { $0.connectionId != nil }
        switch (clients, statusChanges) {
        case (true, nil):
            statusChanges = events.connectionStatusChanged
                .receive(on: DispatchQueue.main)
                .sink { [weak self] change in
                    MainActor.assumeIsolated {
                        self?.connectionStatusChanged(change)
                    }
                }
        case (false, .some):
            statusChanges = nil
        default:
            return
        }
    }

    private func endClients(connectionId: UUID) {
        withdraw { $0.connectionId == connectionId && !$0.isSSHShell }
        for session in sessions(forConnection: connectionId) where session.kind.client != nil {
            session.end(because: .disconnect)
        }
    }

    private func connectionStatusChanged(_ change: ConnectionStatusChange) {
        switch change.status {
        // A cancelled redial reports .disconnected too, with the session still there. Its end calls `end(connectionId:)`.
        case .disconnected, .error:
            endClients(connectionId: change.connectionId)
        case .connected, .connecting:
            return
        }
    }
}
