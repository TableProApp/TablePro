//
//  AgentSession.swift
//  TablePro
//

import Combine
import Foundation

// Both presentations render this one `AIChatViewModel`, so there is one transcript, draft and scroll position.
@MainActor
internal final class AgentSession: ObservableObject, Identifiable {
    internal typealias EngineFactory = @MainActor (_ sessionId: UUID, _ conversationId: UUID?) -> AIChatViewModel

    internal let id: UUID
    internal let connectionId: UUID

    // Each engine subscribes to app events, so a stored session builds one only when a reader shows it.
    private enum Engine {
        case loaded(AIChatViewModel)
        case stored(EngineFactory)
    }

    private var engine: Engine
    private let storedConversationId: UUID?

    // Reading this builds a stored session's engine, so a reader that shows nothing takes `viewModelIfLoaded`.
    internal var viewModel: AIChatViewModel {
        switch engine {
        case .loaded(let viewModel):
            return viewModel
        case .stored(let makeEngine):
            let viewModel = makeEngine(id, storedConversationId)
            engine = .loaded(viewModel)
            observeEngine(viewModel)
            engineDidLoad.send()
            return viewModel
        }
    }

    internal let engineDidLoad = PassthroughSubject<Void, Never>()

    internal var viewModelIfLoaded: AIChatViewModel? {
        guard case .loaded(let viewModel) = engine else { return nil }
        return viewModel
    }

    @Published internal private(set) var status: AgentSessionStatus
    @Published internal private(set) var title: String

    internal let startedAt: Date

    // The rail's order. Opening a session is not work, or a row would jump from under the pointer.
    @Published internal private(set) var lastActiveAt: Date

    // A stopped session or one never opened runs nothing, whatever level its conversation last had.
    internal var holdsSafeModeFloor: Bool {
        guard status != .stopped, let viewModel = viewModelIfLoaded else { return false }
        return viewModel.permission.runsQueries
    }

    private var cancellables: Set<AnyCancellable> = []

    internal init(
        id: UUID = UUID(),
        connectionId: UUID,
        viewModel: AIChatViewModel,
        status: AgentSessionStatus = .ready,
        title: String = "",
        startedAt: Date = Date(),
        lastActiveAt: Date = Date()
    ) {
        self.id = id
        self.connectionId = connectionId
        self.engine = .loaded(viewModel)
        self.storedConversationId = nil
        self.status = status
        self.title = title
        self.startedAt = startedAt
        self.lastActiveAt = lastActiveAt
        observeEngine(viewModel)
    }

    internal init(record: AgentSessionRecord, makeEngine: @escaping EngineFactory) {
        id = record.id
        connectionId = record.connectionId
        engine = .stored(makeEngine)
        storedConversationId = record.conversationId
        status = record.status.isEnded ? record.status : .stopped
        title = record.title
        startedAt = record.startedAt
        lastActiveAt = record.lastActiveAt
    }

    // A session restored from disk or released holds its conversation's id before its transcript.
    internal var conversationId: UUID? {
        guard let viewModel = viewModelIfLoaded else { return storedConversationId }
        return viewModel.activeConversationID ?? viewModel.conversationToRestore
    }

    internal var displayTitle: String {
        title.isEmpty ? String(localized: "New Session") : title
    }

    // A tool-use block mutates its turn rather than `messages`, so each turn is observed as well.
    private func observeEngine(_ viewModel: AIChatViewModel) {
        viewModel.objectWillChange
            .sink { [weak self] _ in
                guard let self else { return }
                self.objectWillChange.send()
                Task { @MainActor [weak self] in
                    self?.observeTurns()
                    self?.refreshDerivedState()
                }
            }
            .store(in: &cancellables)
        observeTurns()
    }

    private var turnCancellables: [UUID: AnyCancellable] = [:]

    private func observeTurns() {
        guard let viewModel = viewModelIfLoaded else { return }
        let live = Set(viewModel.messages.map(\.id))
        turnCancellables = turnCancellables.filter { live.contains($0.key) }
        for turn in viewModel.messages where turnCancellables[turn.id] == nil {
            turnCancellables[turn.id] = turn.objectWillChange
                .sink { [weak self] _ in
                    guard let self else { return }
                    self.objectWillChange.send()
                    Task { @MainActor [weak self] in self?.refreshDerivedState() }
                }
        }
    }

    // A failed session follows the engine, since Retry moves it back through streaming.
    private func refreshDerivedState() {
        guard let viewModel = viewModelIfLoaded else { return }
        let engineStatus = derivedStatus(of: viewModel)
        if status != .stopped, status != engineStatus {
            if engineStatus == .working {
                markActive()
            }
            status = engineStatus
        }
        // Empty lists say nothing about the title of a transcript that is not read yet.
        guard !viewModel.isAwaitingTranscript else { return }
        let derivedTitle = derivedTitle(of: viewModel)
        if title != derivedTitle {
            title = derivedTitle
        }
    }

    // A tool card leaves `streamingState` on `.streaming` while the stream waits on the answer.
    private func derivedStatus(of viewModel: AIChatViewModel) -> AgentSessionStatus {
        if ToolApprovalCenter.shared.hasPending(sessionId: id) { return .waitingOnYou }
        if case .awaitingApproval = viewModel.streamingState { return .waitingOnYou }
        if viewModel.lastMessageFailed { return .failed }
        if viewModel.isStreaming { return .working }
        return .ready
    }

    private func derivedTitle(of viewModel: AIChatViewModel) -> String {
        if let conversationTitle = viewModel.conversations
            .first(where: { $0.id == viewModel.activeConversationID })?.title,
            !conversationTitle.isEmpty {
            return conversationTitle
        }
        let firstUserText = viewModel.messages
            .first { $0.role == .user }?
            .plainText
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard let firstUserText, !firstUserText.isEmpty else { return "" }
        return (firstUserText as NSString).length > 50
            ? String(firstUserText.prefix(47)) + "…"
            : firstUserText
    }

    internal func markActive() {
        lastActiveAt = Date()
    }

    internal func mark(_ newStatus: AgentSessionStatus) {
        guard status != newStatus else { return }
        status = newStatus
    }

    // None of the callers is the user throwing a conversation away, so the transcript is written first.
    internal func stop() {
        if let viewModel = viewModelIfLoaded {
            viewModel.cancelStream()
            viewModel.persistCurrentConversation()
        }
        mark(.stopped)
    }

    // Only once no window shows the session; its next showing reads back from disk what this drops.
    internal func release() {
        viewModelIfLoaded?.releaseLoadedState()
    }

    // Nothing is replayed: a statement waiting for an answer was cancelled by the stop.
    internal func resume() {
        guard status.isEnded else { return }
        mark(.ready)
    }

    internal var record: AgentSessionRecord {
        AgentSessionRecord(
            id: id,
            connectionId: connectionId,
            conversationId: conversationId,
            status: status.isEnded ? status : .stopped,
            title: title,
            startedAt: startedAt,
            lastActiveAt: lastActiveAt
        )
    }
}

// Points at a conversation rather than copying its turns, so the transcript has one home.
internal struct AgentSessionRecord: Codable, Equatable, Identifiable, Sendable {
    internal static let currentSchemaVersion = 1

    internal let id: UUID
    internal let connectionId: UUID
    internal let conversationId: UUID?
    internal let status: AgentSessionStatus
    internal let title: String
    internal let startedAt: Date
    internal let lastActiveAt: Date
    internal let schemaVersion: Int

    internal init(
        id: UUID,
        connectionId: UUID,
        conversationId: UUID?,
        status: AgentSessionStatus,
        title: String,
        startedAt: Date,
        lastActiveAt: Date,
        schemaVersion: Int = AgentSessionRecord.currentSchemaVersion
    ) {
        self.id = id
        self.connectionId = connectionId
        self.conversationId = conversationId
        self.status = status
        self.title = title
        self.startedAt = startedAt
        self.lastActiveAt = lastActiveAt
        self.schemaVersion = schemaVersion
    }

    internal init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UUID.self, forKey: .id)
        connectionId = try container.decode(UUID.self, forKey: .connectionId)
        conversationId = try container.decodeIfPresent(UUID.self, forKey: .conversationId)
        status = try container.decodeIfPresent(AgentSessionStatus.self, forKey: .status) ?? .stopped
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        startedAt = try container.decode(Date.self, forKey: .startedAt)
        lastActiveAt = try container.decodeIfPresent(Date.self, forKey: .lastActiveAt) ?? startedAt
        let storedVersion = try container.decodeIfPresent(Int.self, forKey: .schemaVersion) ?? 0
        schemaVersion = max(storedVersion, Self.currentSchemaVersion)
    }

    private enum CodingKeys: String, CodingKey {
        case id, connectionId, conversationId, status, title, startedAt, lastActiveAt, schemaVersion
    }

    // One per connection, the one last worked in; a tie keeps the one added last. Order otherwise unchanged.
    internal static func compacted(_ records: [AgentSessionRecord]) -> [AgentSessionRecord] {
        var keptIndex: [UUID: Int] = [:]
        for (index, record) in records.enumerated() {
            if let current = keptIndex[record.connectionId],
               records[current].lastActiveAt > record.lastActiveAt {
                continue
            }
            keptIndex[record.connectionId] = index
        }
        let kept = Set(keptIndex.values)
        return records.indices.filter { kept.contains($0) }.map { records[$0] }
    }
}
