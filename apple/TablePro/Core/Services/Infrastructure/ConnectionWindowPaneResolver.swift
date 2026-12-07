//
//  ConnectionWindowPaneResolver.swift
//  TablePro
//

import Foundation

// The window's shape never follows the pane: collapsing chrome during a connect rebuilt the window twice.
internal enum ConnectionWindowPane: Equatable {
    case connecting
    case unavailable(ConnectionUnavailableReason)
    case content
    case empty

    // The rail reads it: with nothing behind the pane, the strip is the only pointer to the window's other connections.
    internal var hasContent: Bool {
        self == .content
    }
}

internal enum ConnectionWindowPaneResolver {
    // awaitsAutoConnect answers .connecting from the start; a timer used to guess it and left a state nothing moved out of.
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

    // Agent mode shows its conversation before a session exists, except over a failed or ended attempt: only the browse side offers its retry and edit actions.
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

    // Any tab count, so the + stays on screen and the content never shifts as tabs open and close.
    // Agent mode's conversation replaces the browse content the tabs belong to.
    internal static func showsTabStrip(
        preferenceEnabled: Bool,
        pane: ConnectionWindowPane,
        contentMode: ConnectionWorkspaceContentMode
    ) -> Bool {
        switch contentMode {
        case .browse:
            return preferenceEnabled && pane == .content
        case .agent:
            return false
        }
    }

    // A lone entry has nothing to switch to. A closing window gets none, which the pane cannot say,
    // since a closing window and an unresolved connection both resolve to `empty`.
    internal static func showsWorkspaceRail(preferenceEnabled: Bool, workspaceCount: Int, isClosing: Bool) -> Bool {
        preferenceEnabled && workspaceCount > 1 && !isClosing
    }
}
