//
//  AgentSessionRegistry.swift
//  TablePro
//

import Combine
import Foundation
import os

// Owns every Assistant engine, so closing a window or disconnecting never destroys a transcript. A connection shows
// one; another runs only while a reply it started finishes, and a launch keeps one per connection.
@MainActor
internal final class AgentSessionRegistry: ObservableObject {
    internal static let shared = AgentSessionRegistry()

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "AgentSessionRegistry")

    @Published internal private(set) var sessions: [AgentSession] = []

    private let store: AgentSessionStore
    private let services: AppServices
    private let makeEngine: AgentSession.EngineFactory

    // One writer: unordered tasks let a stale snapshot land last.
    private var writeTask: Task<Void, Never>?

    private var displayed: [UUID: UUID] = [:]

    private var activityCancellables: [UUID: AnyCancellable] = [:]
    private var floorCancellables: [UUID: AnyCancellable] = [:]

    // Connections a conversation that runs queries holds the Safe Mode floor on, as last reported.
    private var floorHolders: Set<UUID> = []
    private var pendingFloorChecks: Set<UUID> = []
    private let onFloorChange: @MainActor (UUID) -> Void

    // Restored synchronously, before any window exists to mint a second session beside a stored one.
    internal init(
        store: AgentSessionStore = AgentSessionStore(),
        services: AppServices = .live,
        makeEngine: AgentSession.EngineFactory? = nil,
        onFloorChange: (@MainActor (UUID) -> Void)? = nil
    ) {
        self.store = store
        self.services = services
        self.onFloorChange = onFloorChange ?? { AgentModeSafeModeFloor.reapply(for: $0) }
        self.makeEngine = makeEngine ?? { sessionId, conversationId in
            AIChatViewModel(services: services, sessionId: sessionId, restoringConversation: conversationId)
        }
        restore()
    }

    // Earlier builds kept a list of sessions per connection. Their conversations stay in the connection's history;
    // only the session records beyond the latest go, and only once.
    private func restore() {
        let stored = store.load()
        guard !stored.isEmpty else { return }
        let records = AgentSessionRecord.compacted(stored)
        if records.count != stored.count {
            store.save(records)
        }
        sessions = records.map { AgentSession(record: $0, makeEngine: makeEngine) }
        for session in sessions {
            observeActivity(of: session)
        }
    }

    // `@Published` announces before it stores, so the write reads the stamp on the next turn.
    private func observeActivity(of session: AgentSession) {
        activityCancellables[session.id] = session.$lastActiveAt
            .dropFirst()
            .sink { [weak self] _ in
                guard let self else { return }
                self.objectWillChange.send()
                Task { @MainActor [weak self] in self?.persist() }
            }
        observeFloor(of: session)
    }

    // MARK: - Safe Mode floor

    // The level lives on the engine, which a stored session builds only when shown, so both are watched.
    private func observeFloor(of session: AgentSession) {
        let connectionId = session.connectionId
        floorCancellables[session.id] = session.objectWillChange
            .merge(with: session.engineDidLoad)
            .sink { [weak self] _ in self?.scheduleFloorCheck(for: connectionId) }
    }

    private func scheduleFloorCheck(for connectionId: UUID) {
        guard pendingFloorChecks.insert(connectionId).inserted else { return }
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.pendingFloorChecks.remove(connectionId)
            self.checkFloor(for: connectionId)
        }
    }

    private func checkFloor(for connectionId: UUID) {
        let holds = holdsSafeModeFloor(for: connectionId)
        guard holds != floorHolders.contains(connectionId) else { return }
        if holds {
            floorHolders.insert(connectionId)
        } else {
            floorHolders.remove(connectionId)
        }
        onFloorChange(connectionId)
    }

    internal func holdsSafeModeFloor(for connectionId: UUID) -> Bool {
        sessions.contains { $0.connectionId == connectionId && $0.holdsSafeModeFloor }
    }

    // MARK: - Reading

    // Latest first. Two stamped in the same instant list the one added last first.
    internal func sessions(for connectionId: UUID) -> [AgentSession] {
        sessions.enumerated()
            .filter { $0.element.connectionId == connectionId }
            .sorted { lhs, rhs in
                guard lhs.element.lastActiveAt != rhs.element.lastActiveAt else {
                    return lhs.offset > rhs.offset
                }
                return lhs.element.lastActiveAt > rhs.element.lastActiveAt
            }
            .map(\.element)
    }

    internal func session(id: UUID) -> AgentSession? {
        sessions.first { $0.id == id }
    }

    // Falls back to the latest of any, so a window after a relaunch, with every session stopped, carries on.
    internal func currentSession(for connectionId: UUID) -> AgentSession? {
        let owned = sessions(for: connectionId)
        if let id = displayed[connectionId], let match = owned.first(where: { $0.id == id }) {
            return match
        }
        return owned.first { !$0.status.isEnded } ?? owned.first
    }

    // A conversation another session of the connection already holds, so a second engine never writes its transcript.
    internal func otherSession(holding conversationId: UUID, on connectionId: UUID) -> AgentSession? {
        let current = currentSession(for: connectionId)
        return sessions(for: connectionId).first { $0 !== current && $0.conversationId == conversationId }
    }

    internal func setDisplayedSession(_ sessionId: UUID, for connectionId: UUID) {
        guard sessions.contains(where: { $0.id == sessionId && $0.connectionId == connectionId }) else {
            return
        }
        displayed[connectionId] = sessionId
    }

    // MARK: - Writing

    @discardableResult
    internal func startSession(for connectionId: UUID) -> AgentSession {
        let id = UUID()
        let session = AgentSession(
            id: id,
            connectionId: connectionId,
            viewModel: makeEngine(id, nil)
        )
        sessions.append(session)
        displayed[connectionId] = id
        observeActivity(of: session)
        persist()
        attachRemoteTools(to: session)
        scheduleFloorCheck(for: connectionId)
        return session
    }

    @discardableResult
    internal func resolveSession(for connectionId: UUID, startingIfNeeded: Bool) -> AgentSession? {
        if let existing = currentSession(for: connectionId) {
            existing.resume()
            attachRemoteTools(to: existing)
            scheduleFloorCheck(for: connectionId)
            return existing
        }
        guard startingIfNeeded else { return nil }
        return startSession(for: connectionId)
    }

    // An action that would interrupt a reply still streaming gets a conversation of its own beside it.
    @discardableResult
    internal func resolveIdleSession(for connectionId: UUID) -> AgentSession {
        if let current = resolveSession(for: connectionId, startingIfNeeded: false),
           current.viewModelIfLoaded?.isBusy != true {
            return current
        }
        return startSession(for: connectionId)
    }

    // A connection can be hosted by two windows, and one of them closing is not the connection going away.
    internal func stopSessionsIfUnhosted(for connectionId: UUID) {
        guard WindowManager.shared.workspaces(for: connectionId).isEmpty else { return }
        stopSessions(for: connectionId)
    }

    // A failed session is stopped too: it still holds its level, so it would keep the Safe Mode floor with no window.
    internal func stopSessions(for connectionId: UUID) {
        let owned = sessions(for: connectionId)
        let held = owned.filter { $0.status != .stopped }
        for session in held {
            session.stop()
            detachRemoteTools(from: session.id)
        }
        for session in owned {
            session.release()
        }
        if !held.isEmpty {
            persist()
        }
        checkFloor(for: connectionId)
    }

    // A deleted connection, from this Mac or another: nothing can open its sessions again.
    internal func removeSessions(for connectionId: UUID) {
        let owned = sessions.filter { $0.connectionId == connectionId }
        guard !owned.isEmpty else { return }
        for session in owned {
            discard(session)
        }
        sessions.removeAll { $0.connectionId == connectionId }
        displayed[connectionId] = nil
        persist()
        checkFloor(for: connectionId)
    }

    // A session never opened has no engine, so its transcript is deleted from the store directly.
    private func discard(_ session: AgentSession) {
        let engine = session.viewModelIfLoaded
        // Read after the cancel: its save can give a new transcript its id.
        engine?.cancelStream()
        let conversationId = session.conversationId
        detachRemoteTools(from: session.id)
        AIProviderFactory.resetCopilotConversation(sessionId: session.id)
        activityCancellables[session.id] = nil
        floorCancellables[session.id] = nil
        if let engine {
            if let conversationId { engine.deleteStoredConversations([conversationId]) }
            engine.forgetTranscript()
        } else if let conversationId {
            let storage = services.aiChatStorage
            Task { await storage.delete(conversationId) }
        }
    }

    // MARK: - Outside MCP servers

    // Not awaited: a first paint never waits on a remote server. Attaching again keeps a resumed session's tools.
    private func attachRemoteTools(to session: AgentSession) {
        Task { await MCPRemoteToolCoordinator.shared.attach(session: session) }
    }

    // The tools stay registered while another session still holds a server.
    private func detachRemoteTools(from sessionId: UUID) {
        Task { await MCPRemoteToolCoordinator.shared.detach(sessionId: sessionId) }
    }

    // MARK: - Persistence

    internal func persist() {
        let records = sessions.map(\.record)
        let store = store
        writeTask?.cancel()
        writeTask = Task { @MainActor in
            await Task.yield()
            guard !Task.isCancelled else { return }
            store.save(records)
        }
    }

    // For a caller that has to know the write landed; `persist()` books it for the next turn.
    internal func persistNow() {
        writeTask?.cancel()
        writeTask = nil
        for session in sessions {
            session.viewModelIfLoaded?.persistCurrentConversationSynchronously()
        }
        store.save(sessions.map(\.record))
    }

    // A hop at terminate may never run. A session still working is recorded as failed: its reply never finished.
    internal func persistSynchronouslyForTermination() {
        for session in sessions where session.status == .working {
            session.mark(.failed)
        }
        persistNow()
    }
}
