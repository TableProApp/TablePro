//
//  LiveQueries.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI
import TableProTextEngine

internal struct LiveQueryOrigin: Equatable {
    let vaultID: String
    let queryID: String
    // As this Mac's library has it, sent or not.
    let saved: String
}

internal struct LiveEditingEnd: Equatable {
    let code: String
    // False when it never began.
    let hadJoined: Bool
}

// The tabs of one window that edit their query together.
@MainActor
internal final class LiveQueries: ObservableObject {
    private static let logger = Logger(subsystem: "com.TablePro", category: "LiveEditing")
    private static let notKept = "sync.live.not_kept"
    private static let noAccess = "sync.live.no_access"

    @Published private(set) var sessions: [UUID: LiveQuerySession] = [:]
    @Published private(set) var joining: Set<UUID> = []
    // Those whose queries can be edited together.
    @Published var vaultIDs: Set<String> = []
    // A tab that is out of it keeps its last one until the person joins again or closes it.
    @Published private(set) var notices: [UUID: LiveNotice] = [:]

    // After `sessions` changed, for the editor.
    let sessionsChanged = PassthroughSubject<Void, Never>()
    weak var tabs: (any LiveTabOwner)?
    // Whether the person runs it all the same.
    var confirmsRun: @MainActor (LiveRunWarning) async -> Bool = { _ in false }
    // Whether the library was read and no longer has the vault.
    var hasLost: @MainActor (String) -> Bool = { _ in false }

    private let engine: @MainActor () async throws -> any LiveEditingEngine
    private let presenceChanged: @MainActor (LiveQuerySession) -> Void
    private let left: @MainActor (UUID) -> Void
    private var observers: [UUID: Set<AnyCancellable>] = [:]
    private var vaultsObserver: AnyCancellable?

    init(
        engine: @escaping @MainActor () async throws -> any LiveEditingEngine,
        presenceChanged: @escaping @MainActor (LiveQuerySession) -> Void = { _ in },
        left: @escaping @MainActor (UUID) -> Void = { _ in }
    ) {
        self.engine = engine
        self.presenceChanged = presenceChanged
        self.left = left
        vaultsObserver = $vaultIDs.dropFirst().sink { [weak self] _ in
            Task { @MainActor in self?.endStopped() }
        }
    }

    func session(for tabId: UUID?) -> LiveQuerySession? {
        tabId.flatMap { sessions[$0] }
    }

    func isShared(_ tabId: UUID) -> Bool {
        sessions[tabId] != nil || joining.contains(tabId)
    }

    func join(_ tabId: UUID, _ origin: LiveQueryOrigin) async {
        guard sessions[tabId] == nil, !joining.contains(tabId), let tabs else { return }
        tabs.flushLiveTab(tabId)
        guard let sent = tabs.liveTabText(tabId) else { return }
        joining.insert(tabId)
        notices[tabId] = nil
        defer { joining.remove(tabId) }
        let link = SessionLink()
        do {
            let handle = try await engine().openLiveEditing(
                vault: origin.vaultID,
                queryId: origin.queryID,
                saved: origin.saved,
                text: sent,
                listener: LiveQuerySignal { link.session?.sync() }
            )
            // Closed while it joined.
            tabs.flushLiveTab(tabId)
            guard let typed = tabs.liveTabText(tabId) else {
                try? await handle.leave()
                return
            }
            let session = LiveQuerySession(tabId: tabId, vaultID: origin.vaultID, handle: handle, tab: tabs)
            link.session = session
            let shared = handle.attach()
            if Self.isSame(shared, Self.plain(sent)) {
                session.adopt(Self.plain(typed))
            } else if !Self.isSame(typed, origin.saved), !Self.isSame(Self.plain(typed), shared) {
                // The others have another text. This person's own is not poured into it.
                guard tabs.keepInLooseTab(typed, from: tabId) else {
                    notices[tabId] = .ended(LiveEditingEnd(code: Self.notKept, hadJoined: false))
                    try? await handle.leave()
                    return
                }
                session.movedText()
            }
            begin(session)
        } catch {
            Self.logger.notice("Editing together did not start: \(error.publicLogShape, privacy: .public)")
            notices[tabId] = .ended(Self.failure(error))
        }
    }

    func startOver(_ tabId: UUID, _ origin: LiveQueryOrigin) async {
        do {
            try await engine().startLiveQueryOver(vault: origin.vaultID, queryId: origin.queryID)
        } catch {
            Self.logger.notice("Starting over failed: \(error.publicLogShape, privacy: .public)")
            notices[tabId] = .ended(Self.failure(error))
            return
        }
        await join(tabId, origin)
    }

    func leave(_ tabId: UUID) {
        let session = remove(tabId)
        notices[tabId] = nil
        guard let session else { return }
        Task { await session.leave() }
    }

    func acknowledge(_ notice: LiveNotice, in tabId: UUID) {
        if case .ended = notice {
            notices[tabId] = nil
        } else {
            sessions[tabId]?.acknowledge(notice)
        }
    }

    var tabIds: Set<UUID> {
        Set(sessions.keys).union(notices.keys)
    }

    private func begin(_ session: LiveQuerySession) {
        session.onPresenceChange = { [weak self, weak session] in
            guard let self, let session else { return }
            presenceChanged(session)
        }
        sessions[session.tabId] = session
        let tabId = session.tabId
        session.onNotKept = { [weak self, weak session] in
            Task { @MainActor in
                guard let session else { return }
                self?.end(session, LiveEditingEnd(code: Self.notKept, hadJoined: true))
            }
        }
        var held: Set<AnyCancellable> = []
        session.$state
            .sink { [weak self, weak session] state in
                guard let session, case .stopped(let code, false) = state.phase else { return }
                Task { @MainActor in self?.end(session, LiveEditingEnd(code: code, hadJoined: true)) }
            }
            .store(in: &held)
        session.notice
            .sink { [weak self] notice in
                // Once for each new notice, or each cursor that moves would draw the whole tab again.
                if self?.notices[tabId] != notice { self?.notices[tabId] = notice }
                if case .stopped? = notice { Task { @MainActor in self?.endStopped() } }
            }
            .store(in: &held)
        observers[tabId] = held
        presenceChanged(session)
        sessionsChanged.send()
        session.beginHidden()
    }

    // Where the query can't be edited together any more, one that stopped has nothing to join again.
    private func endStopped() {
        for session in sessions.values where !vaultIDs.contains(session.vaultID) {
            guard case .stopped(let end)? = notices[session.tabId] else { continue }
            let code = hasLost(session.vaultID) ? Self.noAccess : end.code
            self.end(session, LiveEditingEnd(code: code, hadJoined: end.hadJoined))
        }
    }

    func vaultIsBack(for tabId: UUID) {
        if case .ended(let end)? = notices[tabId], end.code == Self.noAccess { notices[tabId] = nil }
    }

    private func end(_ session: LiveQuerySession, _ end: LiveEditingEnd) {
        guard sessions[session.tabId] === session, remove(session.tabId) != nil else { return }
        notices[session.tabId] = .ended(end)
        Task { await session.leave() }
    }

    private func remove(_ tabId: UUID) -> LiveQuerySession? {
        observers[tabId] = nil
        guard let session = sessions.removeValue(forKey: tabId) else { return nil }
        // Before the editor saves what it leaves for the tab.
        session.close()
        left(tabId)
        sessionsChanged.send()
        return session
    }

    private static func failure(_ error: any Error) -> LiveEditingEnd {
        guard case .Failed(let info)? = error as? CoreError else { return LiveEditingEnd(code: "", hadJoined: false) }
        return LiveEditingEnd(code: info.code, hadJoined: false)
    }

    private static func isSame(_ left: String, _ right: String) -> Bool {
        (left as NSString).isEqual(to: right)
    }

    // The line ends of the shared text.
    static func plain(_ text: String) -> String {
        guard text.utf16.contains(0x0D) else { return text }
        return (text as NSString)
            .replacingOccurrences(of: "\r\n", with: "\n", options: .literal, range: NSRange(location: 0, length: (text as NSString).length))
            .replacingOccurrences(of: "\r", with: "\n", options: .literal)
    }
}

@MainActor
private final class SessionLink {
    weak var session: LiveQuerySession?
}
