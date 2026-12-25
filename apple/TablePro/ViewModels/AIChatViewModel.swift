//
//  AIChatViewModel.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProPluginKit

@MainActor
final class AIChatViewModel: ObservableObject {
    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "AIChatViewModel")

    enum StreamingState {
        case idle
        case loading
        case streaming(assistantID: UUID)
        case awaitingApproval
        case pausedAtToolLimit(count: Int)
        case failed(AIProviderError?)
    }

    @Published var messages: [ChatTurn] = []
    let composerDraft = ChatComposerDraft()
    @Published var streamingState: StreamingState = .idle
    @Published var errorMessage: String?
    // The fix the failure row offers beside Try Again, for a failure a setting causes.
    @Published var errorFix: AIChatErrorFix?
    @Published var conversations: [AIConversation] = []
    @Published var activeConversationID: UUID?
    // What the open conversation may run. A new one starts at the level chosen last.
    @Published private(set) var permission: AIChatMode
    @Published var showAIAccessConfirmation = false
    @Published var selectedProviderId: UUID?
    @Published var selectedModel: String?
    @Published var availableModels: [UUID: [AIModelInfo]] = [:]
    @Published private(set) var providerSettingsRevision = 0
    private var modelListSources: [UUID: AIModelListSource] = [:]
    private var staleModelLists: Set<UUID> = []
    private var modelListGenerations: [UUID: Int] = [:]
    @Published var attachedContext: [ContextItem] = []
    @Published var attachedImages: [ChatImageInput] = []
    // Files an edit brought back. The stored conversation may still show them, so detaching keeps the file.
    var imagesFromTranscript: Set<String> = []
    // The sent message being rewritten. The conversation keeps it and its replies until the new one is sent.
    @Published var messageEdit: ChatMessageEdit?
    @Published var savedQueries: [SQLFavorite] = []

    @Published var connection: DatabaseConnection?

    var streamFlushClock: StreamFlushClock = ContinuousStreamFlushClock()
    var streamFlushInterval: Duration = .milliseconds(50)

    var tables: [TableInfo] {
        guard let id = connection?.id else { return [] }
        return services.schemaService.tables(for: id)
    }

    // Keyed by name bytes: a schema can hold two tables whose names Swift's String equates.
    @Published var columnsByTable: [CatalogName: [ColumnInfo]] = [:]
    @Published var foreignKeysByTable: [CatalogName: [ForeignKeyInfo]] = [:]

    @Published var currentQuery: String?
    @Published var queryResults: String?
    var editorTarget: AssistantEditorTarget?

    // Lives on `composerDraft`, which publishes it apart from the conversation.
    var inputText: String {
        get { composerDraft.text }
        set { composerDraft.text = newValue }
    }

    var isStreaming: Bool {
        switch streamingState {
        case .loading, .streaming:
            return true
        case .idle, .awaitingApproval, .pausedAtToolLimit, .failed:
            return false
        }
    }

    var isBusy: Bool {
        switch streamingState {
        case .loading, .streaming, .awaitingApproval:
            return true
        case .idle, .pausedAtToolLimit, .failed:
            return prepTask != nil
                || heldTurnAwaitsConnection
                || ToolApprovalCenter.shared.hasPending(sessionId: sessionId)
        }
    }

    var lastMessageFailed: Bool {
        if case .failed = streamingState { return true }
        return false
    }

    var toolLimitPauseCount: Int? {
        if case .pausedAtToolLimit(let count) = streamingState { return count }
        return nil
    }

    var isPausedAtToolLimit: Bool { toolLimitPauseCount != nil }

    var lastError: AIProviderError? {
        if case .failed(let error) = streamingState { return error }
        return nil
    }

    var canRetryLastFailure: Bool {
        lastError?.isRetryable ?? true
    }

    var pendingWalkthroughBeforeSQL: String?
    var pendingWalkthroughSource: QueryEditorAnchor?
    var onDeviceModel: any OnDeviceLanguageModel = SystemOnDeviceLanguageModel()
    var onDeviceTurnID: UUID?
    @Published var onDeviceRefusal: OnDeviceRefusal?
    var queryContextMetadata: any ScopedMetadataProviding
    var inFlightColumnFetches: [CatalogName: Task<Void, Never>] = [:]
    var inFlightSchemaLoad: Task<Void, Never>?
    var relevantTableNames: [String] = []
    var schemaRanker: @Sendable (AISchemaRankingInput) -> [String] = AISchemaContext.relevantTableNames(for:)
    var customSlashCommandNamed: @MainActor (String) -> CustomSlashCommand? = {
        CustomSlashCommandStorage.shared.command(named: $0)
    }
    // A custom command picked from the menu keeps its identity, so Send runs it even when a built-in shares its name.
    var composedCustomCommand: CustomSlashCommand?
    @Published var tableMentions = TableMentionIndex.empty
    var tableMentionSource: [TableInfo] = []
    var tableMentionBuild: Task<Void, Never>?
    var tableMentionObservation: AnyCancellable?
    // Writes run in the order they were booked, and a transcript load waits for the ones before it.
    var lastConversationWrite: Task<Void, Never>?
    var transcriptLoad: Task<Void, Never>?
    // A release bumps it, so a load still reading from disk lands in nothing.
    var transcriptEpoch = 0
    var bulkColumnReadTableCount: Int?
    // Compared by bytes, so a switch between two schemas whose names Swift's String equates drops the cache.
    var schemaCacheScope: CatalogName?
    // A custom command's message carries its rendered schema, so its tables are ranked by the user's words.
    var schemaQuestionOverride: (turnID: UUID, text: String)?
    nonisolated(unsafe) var streamingTask: Task<Void, Never>?
    var prepTask: Task<Void, Never>?

    let services: AppServices
    var chatStorage: AIChatStorage { services.aiChatStorage }
    var cachedSavedQueries: [UUID: SQLFavorite] = [:]
    private var savedQueryCancellables: Set<AnyCancellable> = []
    private var aiSettingsCancellables: Set<AnyCancellable> = []

    static let maxMessageCount = 200

    // Injected, so a restored session keeps the identity the rail, reopening and provider state key on.
    let sessionId: UUID

    // Read when the session is shown: reading every stored conversation at launch is quadratic in sessions.
    var conversationToRestore: UUID?
    private var didRestoreConversation = false

    var hasRestoredConversation: Bool { didRestoreConversation }

    // Restored from disk or released: the session names its conversation and holds none of it yet.
    var isAwaitingTranscript: Bool {
        activeConversationID == nil && conversationToRestore != nil && messages.isEmpty
    }

    // A turn sent during a connect is held, so its tools never run with no connection behind them.
    var isAwaitingConnection = false {
        didSet {
            guard oldValue, !isAwaitingConnection else { return }
            releaseHeldTurn()
        }
    }

    var heldTurnAwaitsConnection = false

    private func releaseHeldTurn() {
        guard heldTurnAwaitsConnection else { return }
        heldTurnAwaitsConnection = false
        startStreaming()
    }

    func markConversationRestored() {
        didRestoreConversation = true
    }

    init(
        services: AppServices = .live,
        sessionId: UUID = UUID(),
        restoringConversation conversationId: UUID? = nil
    ) {
        self.services = services
        self.sessionId = sessionId
        self.conversationToRestore = conversationId
        self.permission = services.appSettings.ai.chatMode
        self.queryContextMetadata = services.databaseManager
        observeSavedQueryUpdates()
        observeAISettingsChanges()
    }

    deinit {
        streamingTask?.cancel()
    }

    func sendMessage() {
        let text = inputText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty || !attachedImages.isEmpty else { return }
        // The turn being streamed may be one the edit replaces.
        guard messageEdit == nil || !isStreaming else { return }

        if let composed = composedCustomCommand,
           let invocation = SlashCommand.invocation(in: text),
           invocation.name.caseInsensitiveCompare(composed.name) == .orderedSame,
           composed.isValid {
            guard !isStreaming else { return }
            composedCustomCommand = nil
            inputText = ""
            Task { await runCustomSlashCommand(composed, body: invocation.body) }
            return
        }
        composedCustomCommand = nil

        if let parsed = SlashCommand.parse(text) {
            runSlashCommand(parsed.command, body: parsed.body)
            return
        }

        if let invocation = SlashCommand.invocation(in: text),
           let command = customSlashCommandNamed(invocation.name),
           command.isValid {
            guard !isStreaming else { return }
            // Cleared now, so a second Return before the task runs finds nothing to send.
            inputText = ""
            Task { await runCustomSlashCommand(command, body: invocation.body) }
            return
        }

        // An edit brings back images sent to another model, and the model can change after an image is attached.
        guard attachedImages.isEmpty || activeModelTakesImages ?? true else {
            clearError()
            errorMessage = Self.imagesNotReadable
            return
        }

        var blocks: [ChatContentBlock] = []
        if !text.isEmpty {
            blocks.append(.text(text))
        }
        blocks.append(contentsOf: attachedContext.map { .attachment($0) })
        blocks.append(contentsOf: attachedImages.map { .image($0) })

        inputText = ""
        attachedContext = []
        attachedImages = []
        applyMessageEdit()
        messages.append(ChatTurn(role: .user, blocks: blocks))
        trimMessagesIfNeeded()
        clearError()

        startStreaming()
    }

    func attachImage(_ image: ChatImageInput) {
        attachedImages.append(image)
    }

    func reportImageAttachmentFailure(_ message: String) {
        errorMessage = message
    }

    func detachImage(at index: Int) {
        guard attachedImages.indices.contains(index) else { return }
        deleteDraftFile(of: attachedImages[index])
        attachedImages.remove(at: index)
    }

    func deleteDraftFile(of image: ChatImageInput) {
        guard let filename = image.cacheFilename, !imagesFromTranscript.contains(filename) else { return }
        AIImageCache.shared.delete(filename: filename)
    }

    var activeProviderSupportsImages: Bool {
        activeModelTakesImages ?? false
    }

    // Nil when no provider is set up.
    private var activeModelTakesImages: Bool? {
        let settings = services.appSettings.ai
        let configID = selectedProviderId ?? settings.activeProviderID
        guard let configID,
              let config = settings.providers.first(where: { $0.id == configID })
        else { return nil }
        return Self.acceptsImages(config: config, model: selectedModel ?? config.model, catalog: .shared)
    }

    static var imagesNotReadable: String {
        String(localized: "This model can't read images. Choose another model or remove the image.")
    }

    // Asking again is about the picture, unlike a new question later in the same conversation.
    func questionNeedsAnotherModel(before index: Int) -> Bool {
        guard activeModelTakesImages == false else { return false }
        let question = messages[..<index].last { turn in
            turn.role == .user && !turn.blocks.contains { if case .toolResult = $0.kind { true } else { false } }
        }
        return question?.blocks.contains { if case .image = $0.kind { true } else { false } } ?? false
    }

    // A router lists text-only models beside vision ones, so the provider's own list narrows its type.
    nonisolated static func acceptsImages(config: AIProviderConfig, model: String, catalog: AIModelCatalog) -> Bool {
        guard let descriptor = AIProviderRegistry.shared.descriptor(for: config.type.rawValue) else { return false }
        return descriptor.supportsImages(
            fetched: catalog.info(providerID: config.id, source: AIModelSource(config: config), modelID: model)
        )
    }

    func sendWithContext(prompt: String, schemaQuestion: String? = nil) {
        let userMessage = ChatTurn(role: .user, blocks: [.text(prompt)])
        schemaQuestionOverride = schemaQuestion.map { (userMessage.id, $0) }
        messages.append(userMessage)
        trimMessagesIfNeeded()
        clearError()
        startStreaming()
    }

    func attach(_ item: ContextItem) {
        guard !attachedContext.contains(where: { $0.stableKey == item.stableKey }) else { return }
        attachedContext.append(item)
        Task { await primeAttachmentData(for: item) }
    }

    func detach(_ item: ContextItem) {
        attachedContext.removeAll { $0.stableKey == item.stableKey }
    }

    func turn(withID id: UUID) -> ChatTurn? {
        messages.first { $0.id == id }
    }

    func cancelStream() {
        clearPendingWalkthrough()
        prepTask?.cancel()
        prepTask = nil
        streamingTask?.cancel()
        streamingTask = nil
        ToolApprovalCenter.shared.cancelAll(sessionId: sessionId)
        settlePendingToolApprovals()

        if case .streaming(let assistantID) = streamingState,
           let idx = messages.firstIndex(where: { $0.id == assistantID }) {
            let turn = messages[idx]
            turn.finishStreamingTextBlock()
            // A reasoning block left streaming stayed open and read "Reasoning…" after Stop.
            for block in turn.blocks where block.isStreaming {
                block.finishStreaming()
            }
            if turn.blocks.isEmpty {
                messages.remove(at: idx)
            } else if turn.outputLimit == nil {
                turn.outputLimit = .stopped
            }
        }
        streamingState = .idle
        persistCurrentConversation()
    }

    func retry() {
        guard lastMessageFailed else { return }
        // The failure stays, so Try Again still works once another model is chosen.
        guard !questionNeedsAnotherModel(before: messages.endIndex) else {
            errorMessage = Self.imagesNotReadable
            return
        }

        if let lastMessage = messages.last, lastMessage.role == .assistant {
            messages.removeLast()
        }

        guard messages.last?.role == .user else { return }

        streamingState = .idle
        errorMessage = nil
        errorFix = nil
        startStreaming()
    }

    func regenerate() {
        guard !isStreaming,
              let lastAssistantIndex = messages.lastIndex(where: { $0.role == .assistant })
        else { return }
        guard !questionNeedsAnotherModel(before: lastAssistantIndex) else {
            clearError()
            errorMessage = Self.imagesNotReadable
            return
        }

        let answeredOnDevice = messages[lastAssistantIndex].providerId == AppleIntelligenceAvailability.providerID
        if !answeredOnDevice {
            AIProviderFactory.copilotDeleteLastTurn(sessionId: sessionId)
        }
        let wasLast = lastAssistantIndex == messages.count - 1
        messages.remove(at: lastAssistantIndex)
        if wasLast, answeredOnDevice, let asked = messages.last, asked.role == .user {
            onDeviceTurnID = asked.id
        }
        clearError()
        startStreaming()
    }

    func clearError() {
        errorMessage = nil
        errorFix = nil
        onDeviceRefusal = nil
        if case .failed = streamingState {
            streamingState = .idle
        }
    }

    func startNewConversation() {
        AIProviderFactory.resetCopilotConversation(sessionId: sessionId)
        cancelStream()
        persistCurrentConversation()
        conversationToRestore = nil
        cancelMessageEdit()
        messages.removeAll()
        activeConversationID = nil
        permission = services.appSettings.ai.chatMode
        clearError()
    }

    // Also the level the next new conversation starts at. A turn keeps the level it started at, so stepping down ends
    // it rather than leaving it to run above the new one.
    func setPermission(_ level: AIChatMode) {
        if level.isBelow(permission), isBusy || streamingTask != nil {
            cancelStream()
        }
        permission = level
        if services.appSettings.ai.chatMode != level {
            services.appSettings.ai.chatMode = level
        }
    }

    // The transcript on screen stays until the chosen one lands, and when its file is gone or a turn started.
    func switchConversation(to id: UUID) {
        guard conversations.contains(where: { $0.id == id }) else { return }
        AIProviderFactory.resetCopilotConversation(sessionId: sessionId)
        cancelStream()
        persistCurrentConversation()
        clearError()
        guard id != activeConversationID else {
            conversationToRestore = nil
            return
        }
        keepTurnsDiskMayTrim()
        if let index = conversations.firstIndex(where: { $0.id == id }), !conversations[index].messages.isEmpty {
            let kept = conversations[index]
            conversations[index].messages = []
            showTranscript(kept)
            return
        }
        conversationToRestore = id
        let storage = chatStorage
        let epoch = transcriptEpoch
        let saved = lastConversationWrite
        transcriptLoad = Task { [weak self] in
            await saved?.value
            let stored = await storage.load(id: id)
            guard let self, self.transcriptEpoch == epoch, self.conversationToRestore == id else { return }
            guard !self.isBusy else {
                self.conversationToRestore = nil
                return
            }
            self.showTranscript(stored)
        }
    }

    // Disk may hold only the last turns of a long transcript, so the ones it may drop stay on its entry.
    private func keepTurnsDiskMayTrim() {
        guard messages.count > AIChatStorage.turnsKeptWhenTrimmed,
              let activeConversationID,
              let index = conversations.firstIndex(where: { $0.id == activeConversationID })
        else { return }
        conversations[index].messages = messages.map { $0.wireSnapshot }
        conversations[index].permission = permission
    }

    // Nil when no transcript was found: the one on screen stays.
    func showTranscript(_ conversation: AIConversation?) {
        conversationToRestore = nil
        guard let conversation else { return }
        cancelMessageEdit()
        activeConversationID = conversation.id
        permission = AIChatMode.reopened(stored: conversation.permission, current: services.appSettings.ai.chatMode)
        // A stored card can never be answered, and older builds saved some still waiting.
        messages = ChatToolCallRepair.settlingPendingApprovals(conversation.messages).map { ChatTurn(wire: $0) }
    }

    // A conversation picked from history never runs above the level chosen now. A reply still running keeps its own.
    func capPermissionForReopen() {
        guard !isBusy, streamingTask == nil else { return }
        permission = AIChatMode.reopened(stored: permission, current: services.appSettings.ai.chatMode)
    }

    // For a session no window shows; the next restore reads back what is written here.
    func releaseLoadedState() {
        if isBusy || streamingTask != nil {
            cancelStream()
        } else {
            persistCurrentConversation()
        }
        let keepsTranscript = messages.count > AIChatStorage.turnsKeptWhenTrimmed
        heldTurnAwaitsConnection = false
        transcriptEpoch &+= 1
        transcriptLoad?.cancel()
        transcriptLoad = nil
        didRestoreConversation = false
        if !keepsTranscript {
            if let activeConversationID {
                conversationToRestore = activeConversationID
            }
            activeConversationID = nil
            cancelMessageEdit()
            messages = []
        }
        conversations = conversations.filter { entry in
            !entry.messages.isEmpty || (keepsTranscript && entry.id == activeConversationID)
        }
        prepTask?.cancel()
        prepTask = nil
        inFlightColumnFetches.values.forEach { $0.cancel() }
        inFlightColumnFetches.removeAll()
        inFlightSchemaLoad?.cancel()
        inFlightSchemaLoad = nil
        columnsByTable = [:]
        foreignKeysByTable = [:]
        relevantTableNames = []
        tableMentionBuild?.cancel()
        tableMentionBuild = nil
        tableMentionObservation = nil
        tableMentionSource = []
        tableMentions = .empty
        bulkColumnReadTableCount = nil
        schemaCacheScope = nil
        schemaQuestionOverride = nil
        queryResults = nil
    }

    func clearPendingWalkthrough() {
        pendingWalkthroughBeforeSQL = nil
        pendingWalkthroughSource = nil
    }

    private func observeAISettingsChanges() {
        services.appEvents.aiSettingsChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] in self?.dropSelectionOfRemovedProvider() }
            .store(in: &aiSettingsCancellables)
        services.appEvents.aiProviderSaved
            .receive(on: RunLoop.main)
            .sink { [weak self] id in self?.providerWasSaved(id) }
            .store(in: &aiSettingsCancellables)
    }

    private func dropSelectionOfRemovedProvider() {
        guard let selectedProviderId,
              !services.appSettings.ai.providers.contains(where: { $0.id == selectedProviderId })
        else { return }
        self.selectedProviderId = nil
        selectedModel = nil
    }

    // A save can bring a new key, which nothing in the provider list shows.
    private func providerWasSaved(_ id: UUID) {
        staleModelLists.insert(id)
        modelListGenerations[id, default: 0] += 1
        providerSettingsRevision += 1
    }

    func modelListIsStale(for config: AIProviderConfig) -> Bool {
        modelListSources[config.id] != AIModelListSource(config: config) || staleModelLists.contains(config.id)
    }

    private enum ModelListOutcome: Sendable {
        case listed([AIModelInfo])
        // The catalog's models for the provider, shown until its own list answers.
        case failed(offline: [AIModelInfo])
        case notReady
    }

    private struct PendingModelList {
        let config: AIProviderConfig
        let apiKey: String?
        let source: AIModelListSource
        let generation: Int
        let catalogRevision: Int
    }

    func loadAvailableModels() async {
        let settings = services.appSettings.ai
        let providerIDs = Set(settings.providers.map(\.id))
        if availableModels.keys.contains(where: { !providerIDs.contains($0) }) {
            availableModels = availableModels.filter { providerIDs.contains($0.key) }
        }
        modelListSources = modelListSources.filter { providerIDs.contains($0.key) }

        let pending = settings.providers.compactMap { config -> PendingModelList? in
            guard modelListIsStale(for: config) else { return nil }
            return PendingModelList(
                config: config,
                apiKey: config.authStyle.usesAPIKey ? services.aiKeyStorage.loadAPIKey(for: config.id) : nil,
                source: AIModelListSource(config: config),
                generation: modelListGenerations[config.id, default: 0],
                catalogRevision: AIModelCatalog.shared.revision(providerID: config.id)
            )
        }
        guard !pending.isEmpty else { return }

        let results = await withTaskGroup(of: (UUID, ModelListOutcome).self) { group in
            for entry in pending {
                let config = entry.config
                let apiKey = entry.apiKey
                let catalogRevision = entry.catalogRevision
                group.addTask {
                    let transport = await AIProviderFactory.createProvider(for: config, apiKey: apiKey)
                    let result = await AIModelCatalog.list(for: config, using: transport)
                    guard let error = result.error else {
                        AIModelCatalog.shared.store(
                            providerID: config.id,
                            models: result.models,
                            ifUnchangedSince: catalogRevision
                        )
                        return (config.id, .listed(result.models))
                    }
                    if error is CancellationError {
                        return (config.id, .notReady)
                    }
                    if case .serverNotRunning? = error as? CopilotError {
                        return (config.id, .notReady)
                    }
                    return (config.id, .failed(offline: result.models))
                }
            }

            var collected: [(UUID, ModelListOutcome)] = []
            for await result in group {
                collected.append(result)
            }
            return collected
        }

        guard !Task.isCancelled else { return }

        for (id, outcome) in results {
            // A save while this fetch was out may have brought a new key: its own fetch decides.
            guard let entry = pending.first(where: { $0.config.id == id }),
                  modelListGenerations[id, default: 0] == entry.generation
            else { continue }
            switch outcome {
            case .notReady:
                continue
            case .listed(let models) where !models.isEmpty:
                availableModels[id] = models
                modelListSources[id] = entry.source
            case .failed where modelListSources[id] == entry.source && availableModels[id]?.contains(where: { !$0.isOffline }) == true:
                break
            case .failed(let offline):
                // Recorded, so a dead server is asked again only after a change or a save.
                availableModels[id] = offline
                modelListSources[id] = entry.source
            case .listed:
                availableModels[id] = []
                modelListSources[id] = entry.source
            }
            staleModelLists.remove(id)
        }
    }

    // A nil payload means a global record moved, which is every connection's business.
    internal func observeSavedQueryUpdates() {
        AppEvents.shared.sqlFavoritesDidUpdate
            .receive(on: RunLoop.main)
            .sink { [weak self] payload in
                guard let self else { return }
                guard payload == nil || payload == self.connection?.id else { return }
                Task { await self.loadSavedQueries() }
            }
            .store(in: &savedQueryCancellables)
    }

    func loadSavedQueries() async {
        guard let connectionId = connection?.id else {
            savedQueries = []
            return
        }
        let favorites = await services.sqlFavoriteManager.fetchFavorites(connectionId: connectionId)
        // The connection can be switched while the read is in flight.
        guard connection?.id == connectionId else { return }
        savedQueries = favorites
        for favorite in favorites {
            cachedSavedQueries[favorite.id] = favorite
        }
    }

    func trimMessagesIfNeeded() {
        let kept = Self.trimmed(messages, limit: Self.maxMessageCount)
        if kept.count != messages.count {
            messages = kept
        }
    }

    // Cuts only whole call/result pairs or whole earlier exchanges, oldest first: a result whose call was cut makes
    // providers refuse the request, and one question can run hundreds of tool rounds, so the exchange being answered
    // keeps its question and its last turn whatever its length.
    static func trimmed(_ turns: [ChatTurn], limit: Int) -> [ChatTurn] {
        var kept = turns
        if let firstQuestion = kept.firstIndex(where: opensRound), firstQuestion > 0 {
            kept.removeFirst(firstQuestion)
        }
        while kept.count > limit {
            let questions = kept.indices.filter { opensRound(kept[$0]) }
            if questions.count > 1 {
                if let pair = oldestPair(in: kept, before: questions[1]) {
                    kept.removeSubrange(pair...(pair + 1))
                } else {
                    kept.removeFirst(questions[1])
                }
                continue
            }
            // The last turn is the one being answered, so a pair always ends before it.
            guard let pair = oldestPair(in: kept, before: kept.count - 1) else { break }
            kept.removeSubrange(pair...(pair + 1))
        }
        return kept
    }

    private static func opensRound(_ turn: ChatTurn) -> Bool {
        guard turn.role == .user else { return false }
        return !turn.blocks.contains { block in
            if case .toolResult = block.kind { return true }
            return false
        }
    }

    // An assistant turn that calls tools, then a user turn holding only results for those calls. Never the turn at 0.
    private static func oldestPair(in turns: [ChatTurn], before end: Int) -> Int? {
        guard end >= 3 else { return nil }
        return (1..<(end - 1)).first { index in
            let call = turns[index]
            let answer = turns[index + 1]
            guard call.role == .assistant, answer.role == .user else { return false }
            let calls = Set(call.blocks.compactMap { block -> String? in
                guard case .toolUse(let use) = block.kind else { return nil }
                return use.id
            })
            let answered = answer.blocks.compactMap { block -> String? in
                guard case .toolResult(let result) = block.kind else { return nil }
                return result.toolUseId
            }
            return !calls.isEmpty && !answered.isEmpty && answered.count == answer.blocks.count
                && Set(answered).isSubset(of: calls)
        }
    }
}

// A change to any of these means another server, so the list on hand no longer describes it.
struct AIModelListSource: Equatable, Sendable {
    let id: UUID
    let type: AIProviderType
    let presetID: String?
    let endpoint: String

    init(config: AIProviderConfig) {
        id = config.id
        type = config.type
        presetID = config.presetID
        endpoint = config.endpoint
    }
}

// The chat panel's model menu for one provider.
enum AIChatModelMenu {
    // The saved and the picked model always appear, even when the provider's list no longer has them.
    static func entries(listed: [AIModelInfo], saved: String, selected: String?) -> [AIModelInfo] {
        var entries = listed
        for id in [saved, selected ?? ""] where !id.isEmpty && !entries.contains(where: { $0.id == id }) {
            entries.append(AIModelInfo(id: id))
        }
        return entries
    }

    // One pass per provider menu: a router lists hundreds of models.
    static func titles(for models: [AIModelInfo]) -> [String: String] {
        var titles = AIModelInfo.titles(for: models)
        for model in models where model.isDeprecated {
            titles[model.id] = String(format: String(localized: "%@ (deprecated)"), titles[model.id] ?? model.label)
        }
        return titles
    }

    static func label(for modelID: String, in listed: [AIModelInfo]) -> String {
        listed.first { $0.id == modelID }?.label ?? modelID
    }
}
