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

    // A lone tab has nothing to switch to, as with the system's window tab bar; Always Show Tab Bar keeps it.
    internal static func showsTabStrip(alwaysShow: Bool, tabCount: Int, pane: ConnectionWindowPane) -> Bool {
        pane == .content && (alwaysShow || tabCount > 1)
    }

    // A lone entry has nothing to switch to. A closing window gets none, which the pane cannot say,
    // since a closing window and an unresolved connection both resolve to `empty`.
    internal static func showsWorkspaceRail(preferenceEnabled: Bool, workspaceCount: Int, isClosing: Bool) -> Bool {
        preferenceEnabled && workspaceCount > 1 && !isClosing
    }
}
