//
//  MainSplitViewController+Connection.swift
//  TablePro
//

import AppKit
import Foundation
import os
import TableProConnectionLibrary

/// The rail asks the window which connection it is showing rather than remembering one, so the
/// window answers from the registry that already knows.
extension MainSplitViewController: WorkspaceRailHost {
    internal var hostedConnectionIds: [UUID] { workspaces.connectionIds }

    internal var selectedConnectionId: UUID? { workspaces.selectedConnectionId }

    internal func selectHostedConnection(_ connectionId: UUID) {
        workspaces.select(connectionId)
    }
}

internal extension MainSplitViewController {
    private static var connectionLogger: Logger {
        Logger(subsystem: "com.TablePro", category: "ConnectionWindow")
    }

    // Every path settles the phase: a workspace that declines to dial silently is one the pane resolver
    // could only time out on. `requested` is a caller asking a workspace not opened to dial on its own.
    func startActivationConnectIfNeeded(requested: Bool = false) {
        guard autoConnect || requested else { return }
        guard ConnectionWindowPhaseMachine.allowsActivationConnect(phase: phase) else { return }
        /// A workspace whose record has gone still names a connection through its session, so the
        /// pane has something to draw and nothing to dial with.
        guard let connection = payloadConnection else {
            transition(to: .unavailable(.notConnected))
            return
        }
        /// A session that is already up is not a dial to skip quietly: the phase still says the
        /// window is coming up, and only a status pass moves it onto the session it already has.
        guard DatabaseManager.shared.activeSessions[connection.id]?.driver == nil else {
            refreshFromActiveSessions()
            return
        }

        /// Reopening a session at launch is the app's gesture, not the user's, so it never runs a
        /// saved script or loads extensions this Mac has not approved on its own. The window waits
        /// in its not-connected state instead, where Connect asks first. Prompting here would also
        /// put one modal per restored connection on screen at startup, which the HIG rules out
        /// twice over.
        guard !ConnectConsent.requiresPrompt(for: connection) else {
            transition(to: .unavailable(.notConnected))
            return
        }
        connect(connection, cancellingPrevious: false, adoptsSSHProfileEdits: false)
    }

    // The menu bar's second connection command does what the state offers: Connect, Reconnect or Stop.
    @objc func retryConnection() {
        guard let connectionId = workspaces.selectedConnectionId,
              let action = menuConnectionAction else { return }
        performConnectionAction(action, for: connectionId)
    }

    var selectedConnectionStatus: ConnectionDisplayStatus {
        guard let workspace = workspaces.selected else { return .notConnected }
        return ConnectionStatusResolver.status(of: workspace)
    }

    var menuConnectionAction: ConnectionStatusAction? {
        guard payloadConnection != nil,
              let action = ConnectionStatusPresentation(selectedConnectionStatus).primaryAction else { return nil }
        guard action != .cancel else { return .cancel }
        return ConnectionWindowPhaseMachine.allowsManualConnect(phase: phase) ? action : nil
    }

    var menuConnectionActionTitle: String {
        ConnectionStatusPresentation(selectedConnectionStatus).primaryActionTitle ?? String(localized: "Reconnect")
    }

    // A cancel stops whichever dial is running: the window's own attempt or the session's reconnect loop.
    func performConnectionAction(_ action: ConnectionStatusAction, for connectionId: UUID) {
        guard let workspace = workspaces.workspace(for: connectionId) else { return }
        switch action {
        case .connect, .reconnect:
            reconnectWorkspaceIfIdle(connectionId)
        case .cancel:
            if case .reconnecting = ConnectionStatusResolver.status(of: workspace) {
                cancelRecovery(for: connectionId)
            } else {
                cancelConnectionAttempt(for: connectionId)
            }
        }
    }

    func cancelRecovery(for connectionId: UUID) {
        DatabaseManager.shared.cancelRecovery(for: connectionId)
    }

    // The connection named, not the one on screen: redialing the selected one tore down the session in use. A person's
    // Connect or Reconnect is the one connect that moves an open session to an edited SSH profile; a link passes false.
    internal func reconnectWorkspace(_ connectionId: UUID, adoptsSSHProfileEdits: Bool = true) {
        guard let workspace = workspaces.workspace(for: connectionId),
              let connection = workspace.connection else { return }
        workspaces.select(connectionId)
        connect(connection, cancellingPrevious: true, adoptsSSHProfileEdits: adoptsSSHProfileEdits)
    }

    // Dials only when the phase allows a manual connect; one already connecting restarts, prompts included.
    internal func reconnectWorkspaceIfIdle(_ connectionId: UUID, adoptsSSHProfileEdits: Bool = true) {
        guard let workspace = workspaces.workspace(for: connectionId) else { return }
        workspaces.select(connectionId)
        guard ConnectionWindowPhaseMachine.allowsManualConnect(phase: workspace.phase) else { return }
        reconnectWorkspace(connectionId, adoptsSSHProfileEdits: adoptsSSHProfileEdits)
    }

    internal func isShowingInKeyWindow(_ connectionId: UUID) -> Bool {
        guard isViewLoaded, view.window?.isKeyWindow == true else { return false }
        return workspaces.selectedConnectionId == connectionId
    }

    /// The window stays open and repaints itself from its own phase once the session entry goes
    /// away, so this only has to end the session. Every other window on the connection hears the
    /// same status change and reaches the same phase on its own.
    @objc func requestDisconnect() {
        guard let connection = payloadConnection else { return }
        Task {
            await ConnectionDisconnectAction.disconnect(
                connectionId: connection.id,
                connectionName: connection.name,
                presentingWindow: view.window
            )
        }
    }

    /// Hands the connection's database file back to the rest of the machine without ending the
    /// session, for the embedded engines that hold one. Asked of the live driver rather than of
    /// the database type, because a DuckDB connection to a Parquet file or a remote Quack server
    /// holds no file lock while its neighbour on a `.duckdb` file does.
    @objc func releaseFileLock(_ sender: Any?) {
        guard let connection = payloadConnection else { return }
        Task {
            await ConnectionFileLockAction.release(
                connectionId: connection.id,
                connectionName: connection.name,
                presentingWindow: view.window
            )
        }
    }

    var canReleaseFileLock: Bool {
        ConnectionFileLockAction.commandTitle(connectionId: workspaces.selectedConnectionId) != nil
    }

    // A lost or reconnecting session still holds its driver and tunnels, so it can be ended too.
    var canDisconnect: Bool {
        guard let connection = payloadConnection else { return false }
        return ConnectionMenuPolicy.showsDisconnect(
            status: selectedConnectionStatus,
            holdsSession: DatabaseManager.shared.session(for: connection.id) != nil
        )
    }

    var canReconnect: Bool {
        menuConnectionAction != nil
    }

    // A connection opened from a link has no saved record, so there is nothing to edit.
    var canEditConnection: Bool {
        guard let connection = payloadConnection else { return false }
        return ConnectionRecoveryPerformer.canEdit(connection)
    }

    @objc func editConnection(_ sender: Any?) {
        guard canEditConnection, let connection = payloadConnection else { return }
        WindowOpener.shared.openConnectionForm(editing: connection.id)
    }

    func cancelConnectionAttempt(for connectionId: UUID) {
        guard let workspace = workspaces.workspace(for: connectionId) else { return }
        workspace.attemptToken = nil
        transition(to: .unavailable(.cancelled), for: connectionId)
        DatabaseManager.shared.invalidateConnectionAttempt(connectionId)
        Task { await DatabaseManager.shared.cancelEnsureConnected(connectionId) }
    }

    func openConnectionList() {
        WindowOpener.shared.openWelcome()
    }

    func performUnavailablePrimaryAction(_ reason: ConnectionUnavailableReason, for connectionId: UUID) {
        guard case .actionRequired(_, let action) = reason else {
            reconnectWorkspace(connectionId)
            return
        }
        guard let connection = workspaces.workspace(for: connectionId)?.connection else { return }
        ConnectionRecoveryPerformer.perform(action, for: connection)
    }

    private func connect(_ connection: DatabaseConnection, cancellingPrevious: Bool, adoptsSSHProfileEdits: Bool) {
        guard let workspace = workspaces.workspace(for: connection.id) else { return }
        let token = UUID()
        workspace.attemptToken = token
        transition(
            to: ConnectionWindowPhaseMachine.onAttemptStarted(phase: workspace.phase),
            for: connection.id
        )

        Task { [weak self] in
            guard await ConnectConsent.confirmIfNeeded(for: connection) else {
                self?.finishAttempt(token, for: connection.id, outcome: .cancelled)
                return
            }
            if cancellingPrevious {
                await DatabaseManager.shared.cancelEnsureConnected(connection.id)
            }
            do {
                try await DatabaseManager.shared.ensureConnected(connection, adoptsSSHProfileEdits: adoptsSSHProfileEdits)
                self?.finishAttempt(token, for: connection.id, outcome: nil)
            } catch {
                Self.connectionLogger.error(
                    "Connect failed for \(connection.id, privacy: .public): \(error.publicLogShape, privacy: .public)"
                )
                if await self?.offerSignInAndReconnect(for: connection, error: error) == true {
                    return
                }
                self?.finishAttempt(
                    token,
                    for: connection.id,
                    outcome: ConnectionFailureClassifier.outcome(
                        for: error,
                        canEditConnection: ConnectionRecoveryPerformer.canEdit(connection)
                    )
                )
            }
        }
    }

    /// A connect that outlives the workspace it was started for has nothing to report to. The
    /// registry entry going away is the generation check: writing a phase back here would
    /// resurrect a connection the user already closed.
    /// A connect that failed only because a sign-in expired is recoverable, so offer it here rather
    /// than leaving the user on an error screen whose only button repeats the same failure.
    ///
    /// Returns true when a sign-in succeeded and a fresh attempt has started. The caller then skips
    /// `finishAttempt`, because `reconnectWorkspace` has already issued a new attempt token and this
    /// one is no longer current. Declining returns false and falls through to the normal failure.
    private func offerSignInAndReconnect(for connection: DatabaseConnection, error: Error) async -> Bool {
        guard let provider = ConnectionSignInRegistry.provider(
            for: error,
            fields: connection.additionalFields
        ) else {
            return false
        }
        let signedIn = await ConnectionSignInPrompt.offer(
            provider,
            for: error,
            fields: ConnectionSignInRegistry.fields(for: connection),
            window: view.window
        )
        guard signedIn else { return false }
        reconnectWorkspace(connection.id)
        return true
    }

    func finishAttempt(_ token: UUID, for connectionId: UUID, outcome: ConnectionAttemptOutcome?) {
        guard let workspace = workspaces.workspace(for: connectionId) else { return }
        let isCurrentAttempt = workspace.attemptToken == token
        if isCurrentAttempt { workspace.attemptToken = nil }

        guard let outcome else {
            refreshFromActiveSessions()
            return
        }

        transition(
            to: ConnectionWindowPhaseMachine.onAttemptFinished(
                phase: workspace.phase,
                isCurrentAttempt: isCurrentAttempt,
                outcome: outcome
            ),
            for: connectionId
        )
    }
}
