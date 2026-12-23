//
//  RunningWorkProviders.swift
//  TablePro
//

import Foundation

@MainActor
internal enum RunningWorkProviders {
    internal static let live: [@MainActor () -> [RunningWork]] = [
        { queries(in: WindowManager.shared.hostedCoordinators()) },
        { terminals(in: WindowManager.shared.hostedCoordinators()) },
        { WindowManager.shared.hostedWorkspaces().compactMap(\.serverShell.runningWork) },
        { agentReplies(in: AgentSessionRegistry.shared.sessions) },
        { CompareSyncRunRegistry.shared.runningWork() }
    ]

    // A table tab loading rows is navigation, not work the user started; only an editor tab's run counts.
    internal static func queries(in coordinators: [MainContentCoordinator]) -> [RunningWork] {
        var seen: Set<UUID> = []
        var items: [RunningWork] = []
        for coordinator in coordinators {
            for tab in coordinator.tabManager.tabs
            where tab.tabType == .query && coordinator.tabExecution.isBusy(tab.id) && seen.insert(tab.id).inserted {
                let tabId = tab.id
                items.append(RunningWork(
                    kind: .query,
                    subject: tab.title,
                    connectionName: coordinator.connection.name,
                    connectionIds: [coordinator.connectionId],
                    windowId: coordinator.windowId,
                    tabId: tabId,
                    cancel: { [weak coordinator] in coordinator?.stopExecution(for: tabId) }
                ))
            }
        }
        return items
    }

    // A shell waiting at its prompt or a client waiting for a statement loses nothing, so only a program at work counts.
    internal static func terminals(
        in coordinators: [MainContentCoordinator],
        session: (UUID) -> TerminalTabSession? = { TerminalSessions.shared.session(forTab: $0) },
        isAtWork: (TerminalTabSession) -> Bool = { $0.isAtWork }
    ) -> [RunningWork] {
        var seen: Set<UUID> = []
        var items: [RunningWork] = []
        for coordinator in coordinators {
            for tab in coordinator.tabManager.tabs where tab.tabType == .terminal && seen.insert(tab.id).inserted {
                guard let terminal = session(tab.id), isAtWork(terminal) else { continue }
                var kind = RunningWorkKind.terminalProgram
                if case .sshShell = terminal.kind { kind = .sshShell }
                items.append(RunningWork(
                    kind: kind,
                    subject: terminal.title,
                    connectionName: terminal.kind.connectionId == nil ? "" : coordinator.connection.name,
                    connectionIds: Set([terminal.kind.connectionId].compactMap { $0 }),
                    windowId: coordinator.windowId,
                    tabId: tab.id,
                    cancel: { [weak terminal] in terminal?.close() }
                ))
            }
        }
        return items
    }

    internal static func agentReplies(in sessions: [AgentSession]) -> [RunningWork] {
        sessions.filter(\.status.isBusy).map { session in
            RunningWork(
                id: session.id,
                kind: .agentReply,
                subject: session.displayTitle,
                connectionName: DatabaseManager.shared.session(for: session.connectionId)?.connection.name
                    ?? ConnectionStorage.shared.loadConnection(id: session.connectionId)?.name
                    ?? "",
                connectionIds: [session.connectionId],
                cancel: { [weak session] in session?.stop() }
            )
        }
    }
}
