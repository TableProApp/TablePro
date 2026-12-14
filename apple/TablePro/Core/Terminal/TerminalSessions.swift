import Combine
import Foundation

// Every terminal tab's program, by the tab that shows it. Closing the tab ends it; the module going off or the app
// quitting ends them all. A client also ends with its connection, so the registry follows connection status only while
// a client runs.
@MainActor
final class TerminalSessions {
    static let shared = TerminalSessions()

    private struct PendingLaunch {
        let owner: UUID?
        let connectionId: UUID?
        let tabId: UUID?
    }

    private var entries: [UUID: TerminalTabSession] = [:]
    // Opens still running: a tab close, a disconnect or the module going off withdraws them, and a result that
    // arrives after is closed at once.
    private var launches: [UUID: PendingLaunch] = [:]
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

    // Nil while the tab already has a Reopen running: one at a time, so a second cannot close the first's program.
    func beginLaunch(owner: UUID? = nil, connectionId: UUID? = nil, tabId: UUID? = nil) -> UUID? {
        if let tabId, launches.values.contains(where: { $0.tabId == tabId }) {
            return nil
        }
        let ticket = UUID()
        launches[ticket] = PendingLaunch(owner: owner, connectionId: connectionId, tabId: tabId)
        return ticket
    }

    // The window that asked closed, so nothing it started may land after.
    func withdrawLaunches(owner: UUID) {
        launches = launches.filter { $0.value.owner != owner }
    }

    func isLaunchCurrent(_ ticket: UUID) -> Bool {
        launches[ticket] != nil
    }

    func finishLaunch(_ ticket: UUID) {
        launches.removeValue(forKey: ticket)
    }

    var hasPendingLaunches: Bool {
        !launches.isEmpty
    }

    func register(_ session: TerminalTabSession) {
        entries[session.tabId]?.end()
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
        launches = launches.filter { $0.value.tabId != tabId }
        entries.removeValue(forKey: tabId)?.end()
        followConnectionsWhileClientsRun()
    }

    func end(tabIds: [UUID]) {
        for tabId in tabIds {
            end(tabId: tabId)
        }
    }

    // Before the connection's transport goes. The tab stays, showing that its client ended.
    func end(connectionId: UUID) {
        launches = launches.filter { $0.value.connectionId != connectionId }
        for session in sessions(forConnection: connectionId) {
            session.endForDisconnect()
        }
    }

    // The module went off or the app is quitting. With `closingTabs`, every window drops its terminal tabs too.
    func endAll(closingTabs: Bool = false) {
        if closingTabs {
            for coordinator in MainContentCoordinator.activeCoordinators.values {
                coordinator.closeTerminalTabs()
            }
        }
        let ending = Array(entries.values)
        entries.removeAll()
        launches.removeAll()
        followConnectionsWhileClientsRun()
        for session in ending {
            session.end()
        }
    }

    private func followConnectionsWhileClientsRun() {
        let clients = entries.values.contains { $0.kind.connectionId != nil }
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

    private func connectionStatusChanged(_ change: ConnectionStatusChange) {
        switch change.status {
        case .disconnected, .error:
            end(connectionId: change.connectionId)
        case .connected, .connecting:
            return
        }
    }
}
