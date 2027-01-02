import AppKit
import Foundation

/// How a tab that belongs to another window is found and put in front of the reader.
///
/// Both questions go through the window layer, which is the record of what is actually on screen.
/// `MainContentCoordinator.allActiveCoordinators()` is a registry of every coordinator SwiftUI has
/// built and can hold one whose window is gone, so a reveal resolved through it can select a tab
/// nobody can see. Held as one injected value because a unit test has no windows.
@MainActor
internal struct HostedTabRouting {
    /// The coordinators for a connection that a window actually hosts.
    internal var coordinators: (UUID) -> [MainContentCoordinator]

    /// Brings one of those coordinators' tabs forward, its connection workspace with it.
    ///
    /// One window hosts several connections, so raising it is not enough: the connection the tab
    /// belongs to has to be the one that window is showing, or the reader is handed a window
    /// displaying a different connection's tabs.
    ///
    /// - Returns: whether the tab was made visible. False is the caller's cue to open the content
    ///   itself rather than leave the click doing nothing.
    internal var reveal: (MainContentCoordinator, UUID) -> Bool

    /// Every coordinator a window hosts, whatever its connection.
    internal var allCoordinators: () -> [MainContentCoordinator] = { [] }

    internal static let live = HostedTabRouting(
        coordinators: { WindowManager.shared.coordinators(for: $0) },
        reveal: { coordinator, tabId in
            /// This coordinator's own window, not `WindowManager.window(for:)`. Detaching a tab
            /// leaves one connection hosted by several windows, and that lookup names an arbitrary
            /// one of them, so raising it can leave the tab the reader asked for off screen while
            /// reporting success.
            guard let windowId = coordinator.windowId,
                  let window = WindowLifecycleMonitor.shared.window(for: windowId),
                  let host = window.contentViewController as? MainSplitViewController,
                  host.workspaces.contains(coordinator.connectionId) else { return false }
            host.selectHostedConnection(coordinator.connectionId)
            coordinator.tabManager.selectedTabId = tabId
            window.makeKeyAndOrderFront(nil)
            return true
        },
        allCoordinators: { WindowManager.shared.hostedCoordinators() }
    )
}

internal extension HostedTabRouting {
    /// The hosted tab editing this file, on whichever connection holds it. Asked of the tabs
    /// themselves, so a tab that closed, moved or changed file cannot leave a stale answer behind.
    func tab(editing fileURL: URL) -> (coordinator: MainContentCoordinator, tabId: UUID)? {
        for coordinator in allCoordinators() {
            guard let match = coordinator.tabManager.tabs.first(where: { $0.content.sourceFileURL == fileURL }) else {
                continue
            }
            return (coordinator, match.id)
        }
        return nil
    }

    @discardableResult
    func revealTab(editing fileURL: URL) -> Bool {
        guard let match = tab(editing: fileURL) else { return false }
        return reveal(match.coordinator, match.tabId)
    }

    // As a file does, a team's query has one tab in the app, whichever connection it was opened on.
    func revealTab(editing origin: TeamQueryOrigin) -> MainContentCoordinator? {
        for coordinator in allCoordinators() {
            let match = coordinator.tabManager.tabs.first { $0.content.teamOrigin?.rowID == origin.rowID }
            if let match, reveal(coordinator, match.id) { return coordinator }
        }
        return nil
    }

    // A query has one session in the app, and a restored window can have a second tab of it.
    func revealSharedTab(of origin: LiveQueryOrigin, besides tabId: UUID) -> Bool {
        for coordinator in allCoordinators() {
            let match = coordinator.tabManager.tabs.first { tab in
                guard tab.id != tabId, let other = tab.content.teamOrigin else { return false }
                return other.teamID == origin.vaultID && other.id == origin.queryID && coordinator.liveQueries.isShared(tab.id)
            }
            if let match, reveal(coordinator, match.id) { return true }
        }
        return false
    }

    /// Reveals the first tab of the connection that matches, trying the next one when a reveal
    /// fails, so a tab whose window has gone does not stop the search.
    @discardableResult
    func revealFirstTab(of connectionId: UUID, where matches: (QueryTab) -> Bool) -> Bool {
        for coordinator in coordinators(connectionId) {
            guard let match = coordinator.tabManager.tabs.first(where: matches) else { continue }
            if reveal(coordinator, match.id) { return true }
        }
        return false
    }
}
