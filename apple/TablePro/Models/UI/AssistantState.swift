//
//  AssistantState.swift
//  TablePro
//

import Combine
import Foundation

// It does not own a session. `AgentSessionRegistry` does, so a session outlives the window.
@MainActor
internal final class AssistantState: ObservableObject {
    @Published internal var context: AssistantContext = .empty
    internal var editorSnapshot: (() -> AssistantEditorSnapshot)?

    private let connectionId: UUID?
    private let registry: AgentSessionRegistry

    @Published internal private(set) var isActivated = false

    private var sessionCancellable: AnyCancellable?
    private var observedSessionId: UUID?

    internal init(connectionId: UUID? = nil, registry: AgentSessionRegistry = .shared) {
        self.connectionId = connectionId
        self.registry = registry
    }

    internal var session: AgentSession? {
        guard let connectionId else { return nil }
        return registry.currentSession(for: connectionId)
    }

    internal var viewModelIfActivated: AIChatViewModel? {
        session?.viewModelIfLoaded
    }

    @discardableResult
    internal func activate(connection: DatabaseConnection? = nil) -> AIChatViewModel? {
        guard let connectionId else { return nil }
        guard let session = registry.resolveSession(for: connectionId, startingIfNeeded: true) else {
            return nil
        }
        return present(session, connection: connection)
    }

    @discardableResult
    internal func activateIdleSession(connection: DatabaseConnection? = nil) -> AIChatViewModel? {
        guard let connectionId else { return nil }
        return present(registry.resolveIdleSession(for: connectionId), connection: connection)
    }

    // A history pick that another session holds, shown as an activation shows one: transcript read back, level capped.
    @discardableResult
    internal func present(sessionId: UUID, connection: DatabaseConnection?) -> AIChatViewModel? {
        guard let connectionId else { return nil }
        registry.setDisplayedSession(sessionId, for: connectionId)
        guard let session = registry.resolveSession(for: connectionId, startingIfNeeded: false),
              session.id == sessionId else { return nil }
        let viewModel = present(session, connection: connection)
        viewModel.capPermissionForReopen()
        return viewModel
    }

    internal func followDisplayedSession() {
        guard isActivated else { return }
        // The pane draws the session it follows, and a stored session has no engine until something reads it.
        _ = session?.viewModel
        follow(session)
    }

    private func present(_ session: AgentSession, connection: DatabaseConnection?) -> AIChatViewModel {
        if let connection, session.viewModel.connection?.id != connection.id {
            session.viewModel.connection = connection
        }
        session.viewModel.restoreConversationsIfNeeded()
        follow(session)
        if !isActivated { isActivated = true }
        return session.viewModel
    }

    private func follow(_ session: AgentSession?) {
        guard session?.id != observedSessionId else { return }
        observedSessionId = session?.id
        sessionCancellable = session?.objectWillChange
            .sink { [weak self] _ in self?.objectWillChange.send() }
        objectWillChange.send()
    }

    internal func teardown() {
        sessionCancellable = nil
        observedSessionId = nil
        context = .empty
        isActivated = false
    }
}
