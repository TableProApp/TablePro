//
//  ConnectionWindowPaneResolver.swift
//  TablePro
//

import Foundation

/// What the window puts in its detail pane for one connection, and nothing else.
///
/// The window's own shape is deliberately not a function of this. It used to be: a `hidesChrome`
/// arm collapsed the sidebar and the inspector for every pane with no session behind it, so a
/// connect slower than half a second made the window rebuild itself twice, once on the way into
/// the wait and once on the way out. Measured on a PostgreSQL connection reached through an SSH
/// jump host: a blank window for 0.5s, a collapsed-chrome progress screen for 1.0s, then the
/// chrome back with the toolbar's twelve items arriving at once. The HIG asks for the opposite of
/// all three, and Console and Music both open on a full sidebar and toolbar with the content area
/// empty.
internal enum ConnectionWindowPane: Equatable {
    case connecting
    case unavailable(ConnectionUnavailableReason)
    case content
    case empty

    /// Whether a session is behind this pane. The rail reads it, because a connection with nothing
    /// to show is a connection whose object browser and tab strip name nothing, and the strip is
    /// then the only thing on screen pointing at the others the window holds.
    internal var hasContent: Bool {
        self == .content
    }
}

internal enum ConnectionWindowPaneResolver {
    /// `awaitsAutoConnect` is the window's own intent to dial, known at the moment the workspace is
    /// built, so it is answered as `.connecting` rather than as "not connected yet". The distinction
    /// used to be drawn by a timer: `.idle` reported nothing for half a second and fell back to
    /// `.notConnected` if a dial never started. A state reached by a timeout is a state nothing
    /// transitions into, so `startActivationConnectIfNeeded` now settles every path that declines to
    /// dial, and the resolver answers from facts alone.
    internal static func pane(
        phase: ConnectionWindowPhase,
        hasConnection: Bool,
        hasRenderableSession: Bool,
        awaitsAutoConnect: Bool = false
    ) -> ConnectionWindowPane {
        switch phase {
        case .closing:
            return .empty
        case .connected:
            return hasRenderableSession ? .content : .empty
        case .idle:
            if hasRenderableSession { return .content }
            guard hasConnection else { return .empty }
            return awaitsAutoConnect ? .connecting : .unavailable(.notConnected)
        case .connecting:
            guard hasConnection else { return .empty }
            return .connecting
        case .unavailable(let reason):
            return hasConnection ? .unavailable(reason) : .empty
        }
    }

    /// Which of a workspace's two trees fills the detail column: the browse content or the agent's
    /// conversation.
    ///
    /// Agent mode draws its conversation before a session exists on purpose: the prompt the user
    /// typed is the thing they are waiting with, and hiding it until the connect lands means typing
    /// into nothing and then watching the conversation flash in. It does not preempt a pane with
    /// nothing to connect to, though. A failed, cancelled or disconnected attempt carries the error,
    /// the Retry, the sign-in or edit action and Manage Connections, and those live on the browse
    /// side's unavailable screen; a composer with none of them is a dead end whichever mode the
    /// window is in.
    internal static func detailMode(
        for pane: ConnectionWindowPane,
        contentMode: ConnectionWorkspaceContentMode
    ) -> ConnectionWorkspaceContentMode {
        switch contentMode {
        case .browse:
            return .browse
        case .agent:
            switch pane {
            case .connecting, .content:
                return .agent
            case .unavailable, .empty:
                return .browse
            }
        }
    }

    /// The tab strip's band is a list of tabs, so it appears only when there is a list worth
    /// showing: content behind it, and more than one tab in it. A window with a single tab keeps
    /// the chrome it always had, which is what the system does too.
    ///
    /// Agent mode never shows it. The tabs belong to the browse content, which the conversation has
    /// replaced in the detail column, so a band over the conversation offered tabs a click could
    /// select without anything on screen changing.
    internal static func showsTabStrip(
        for pane: ConnectionWindowPane,
        tabCount: Int,
        contentMode: ConnectionWorkspaceContentMode
    ) -> Bool {
        switch contentMode {
        case .browse:
            return pane == .content && tabCount > 1
        case .agent:
            return false
        }
    }

    // The setting alone shows the strip, with one entry too, so it never comes and goes on its own.
    // A closing window gets none, which the pane cannot say, since a closing window and an
    // unresolved connection both resolve to `empty`.
    internal static func showsWorkspaceRail(preferenceEnabled: Bool, isClosing: Bool) -> Bool {
        preferenceEnabled && !isClosing
    }
}
