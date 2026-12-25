import SwiftUI

struct AIChatPanelView: View {
    @ObservedObject private var slashCommandStorage = CustomSlashCommandStorage.shared

    let connection: DatabaseConnection
    var currentQuery: String?
    var queryResults: String?
    var editorTarget: AssistantEditorTarget?
    var editorSnapshot: (() -> AssistantEditorSnapshot)?

    @ObservedObject var viewModel: AIChatViewModel
    @ObservedObject private var aiSettings = AppSettingsManager.shared.aiSlice
    @ObservedObject private var copilotService = CopilotService.shared

    private var hasConfiguredProvider: Bool {
        aiSettings.value.hasActiveProvider
    }

    // Only a card a turn still waits on may take Return and Escape.
    private var primaryPendingToolUseId: String? {
        for turn in viewModel.messages {
            for block in turn.blocks {
                guard case .toolUse(let useBlock) = block.kind,
                      case .pending = useBlock.approvalState,
                      ToolApprovalCenter.shared.isAwaiting(sessionId: viewModel.sessionId, toolUseId: useBlock.id)
                else { continue }
                return useBlock.id
            }
        }
        return nil
    }

    var body: some View {
        VStack(spacing: 0) {
            if !hasConfiguredProvider && viewModel.messages.isEmpty {
                setUpState
            } else if viewModel.messages.isEmpty {
                if let failure = AIChatFailure(viewModel: viewModel) {
                    failedState(failure)
                } else {
                    emptyState
                }
            } else {
                AIChatTranscriptView(viewModel: viewModel)
            }

            // Shown without a provider too: with no composer, its Cancel is the only way out of an edit.
            if viewModel.messageEdit != nil {
                messageEditNotice
            }
            if hasConfiguredProvider {
                inputArea
            } else if !viewModel.messages.isEmpty {
                setUpNotice
            }
        }
        .environment(\.chatPrimaryPendingToolUseId, primaryPendingToolUseId)
        .environment(\.chatApprovalConnectionName, connection.name)
        .environment(\.chatApprovalSessionId, viewModel.sessionId)
        .environmentObject(viewModel)
        .onAppear {
            viewModel.connection = connection
            viewModel.trackTableMentions()
        }
        .onValueChange(of: connection.id) { _, _ in
            viewModel.connection = connection
        }
        .task(id: ModelListTrigger(
            sources: aiSettings.value.providers.map(AIModelListSource.init(config:)),
            savedRevision: viewModel.providerSettingsRevision,
            isCopilotRunning: copilotService.status == .running
        )) {
            await viewModel.loadAvailableModels()
        }
        .task(id: connection.id) {
            await viewModel.loadSavedQueries()
        }
        .messageAlert(aiAccessRequest)
    }

    // MARK: - Allow AI Access

    private var aiAccessRequest: Binding<MessageAlertRequest?> {
        Binding(
            get: {
                guard viewModel.showAIAccessConfirmation else { return nil }
                let content = AIAccessPrompt.content(connectionName: connection.name, providerName: sendingProviderName)
                return MessageAlertRequest(
                    id: AIAccessPrompt.requestId,
                    content: content,
                    failure: nil,
                    respond: { [viewModel] result in
                        switch AIAccessPrompt.answer(to: result) {
                        case .allow(let remember): viewModel.confirmAIAccess(remember: remember)
                        case .deny(let remember): viewModel.denyAIAccess(remember: remember)
                        }
                    },
                    perform: { _ in }
                )
            },
            set: { request in
                if request == nil { viewModel.showAIAccessConfirmation = false }
            }
        )
    }

    private var sendingProviderName: String? {
        let settings = aiSettings.value
        let providerId = viewModel.selectedProviderId ?? settings.activeProviderID
        return settings.providers.first { $0.id == providerId }?.displayName
    }

    // MARK: - States

    // A new conversation offers prompts built from this connection's tables (HIG Generative AI, curated suggestions).
    private var emptyState: some View {
        UnavailableStateView {
            Label(
                String(format: String(localized: "Ask About “%@”"), connection.name),
                systemImage: "sparkles"
            )
        } description: {
            Text(String(localized: "Answers can be wrong. Check a query before you run it."))
        } actions: {
            VStack(spacing: 8) {
                ForEach(AssistantSuggestions.prompts(tables: viewModel.tableMentions.baseTableNames), id: \.self) { prompt in
                    Button {
                        viewModel.inputText = prompt
                        viewModel.composerDraft.focusRequest &+= 1
                    } label: {
                        Text(prompt)
                            .multilineTextAlignment(.center)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity)
                    }
                    .secondaryActionStyle()
                    .flexibleButtonSizing()
                    .help(String(localized: "Put this question in the message field"))
                }
            }
            .frame(maxWidth: 320)
        }
    }

    private static let setUpTitle = String(localized: "Set Up the Assistant")
    private static let setUpDetail = String(localized: "Choose a provider in Settings to start.")

    private var setUpState: some View {
        // Not prominent: the pane sits beside a query tab, whose Run is the window's one prominent button.
        StatePane(.empty(PaneState.Empty(
            title: Self.setUpTitle,
            message: Self.setUpDetail,
            systemImage: "sparkles",
            secondary: [PaneAction(String(localized: "Open Settings")) {
                WindowOpener.shared.openSettings(tab: .ai)
            }]
        )))
    }

    // A transcript outlives the provider that wrote it, so the pane keeps it readable with a way back.
    private var setUpNotice: some View {
        NoticeBar(
            severity: .warning,
            message: Self.setUpTitle,
            detail: Self.setUpDetail,
            actions: (viewModel.isStreaming
                ? [PaneAction(String(localized: "Stop Generating")) { viewModel.cancelStream() }]
                : []) + [PaneAction(String(localized: "Open Settings")) { WindowOpener.shared.openSettings(tab: .ai) }]
        )
        .frame(maxWidth: .infinity)
    }

    private var messageEditNotice: some View {
        NoticeBar(
            severity: .info,
            message: String(localized: "Editing a Sent Message"),
            detail: String(localized: "Sending it replaces the message and the replies after it."),
            actions: [PaneAction(String(localized: "Cancel")) { viewModel.cancelMessageEdit() }],
            systemImage: "pencil"
        )
        .frame(maxWidth: .infinity)
    }

    private func failedState(_ failure: AIChatFailure) -> some View {
        AIChatFailureState(failure: failure)
    }

    // MARK: - Composer

    private var inputArea: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !viewModel.attachedContext.isEmpty {
                AIChatContextTokens(items: viewModel.attachedContext) { viewModel.detach($0) }
            }

            if !viewModel.attachedImages.isEmpty {
                composerImageChipStrip
            }

            let acceptsImages = viewModel.activeProviderSupportsImages
            ChatComposerDraftReader(draft: viewModel.composerDraft) { text in
                composer(text: text, acceptsImages: acceptsImages)
            }

            // The narrow pane drops the menus' words before it drops a control; help and VoiceOver keep the names.
            ViewThatFits(in: .horizontal) {
                controlsRow(compact: false)
                controlsRow(compact: true)
            }
            .controlSize(.small)
        }
        .frame(maxWidth: .infinity)
        .padding(8)
    }

    private func controlsRow(compact: Bool) -> some View {
        HStack(alignment: .center, spacing: 4) {
            mentionMenu
            slashCommandMenu
            permissionMenu(compact: compact)
            modelPicker(compact: compact)
            Spacer(minLength: 4)
            sendOrStopButton
        }
    }

    // Built by the draft reader on each keystroke, so it takes what it shows rather than looking it up again.
    private func composer(text: Binding<String>, acceptsImages: Bool) -> some View {
        ChatComposerView(
            text: text,
            placeholder: String(localized: "Ask about your database…"),
            maxLines: 5,
            focusRequest: viewModel.composerDraft.focusRequest,
            mentionCandidates: { mentionCandidates(forQuery: $0) },
            onSubmit: {
                updateContext()
                viewModel.sendMessage()
            },
            onCancel: { viewModel.cancelMessageEdit() },
            onAttach: { item in
                viewModel.attach(item)
            },
            acceptsImages: acceptsImages,
            onAttachImages: { images in
                for image in images {
                    viewModel.attachImage(image)
                }
            },
            onImageAttachmentFailed: { message in
                viewModel.reportImageAttachmentFailure(message)
            }
        )
    }

    private var composerImageChipStrip: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 8) {
                ForEach(Array(viewModel.attachedImages.enumerated()), id: \.offset) { index, image in
                    AIChatComposerImageChip(input: image) {
                        viewModel.detachImage(at: index)
                    }
                }
            }
            .padding(.vertical, 2)
        }
    }

    // This conversation's level. The footnotes say what it allows and whether Safe Mode holds it back here.
    private func permissionMenu(compact: Bool) -> some View {
        let level = viewModel.permission
        let cap = level.safeModeCap(liveSafeModeLevel)
        return Menu {
            Picker(String(localized: "Permission"), selection: permissionBinding) {
                ForEach(AIChatMode.allCases) { mode in
                    Label(mode.displayName, systemImage: mode.symbolName)
                        .tag(mode)
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
            Divider()
            Text(level.helpText)
            if let cap {
                Text(cap)
            }
        } label: {
            Label(level.displayName, systemImage: level.symbolName)
                .labelStyle(.adaptive(iconOnly: compact))
                .lineLimit(1)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .help(cap ?? level.helpText)
        .menuAccessibilityLabel(String(format: String(localized: "Permission: %@"), level.displayName))
    }

    private var permissionBinding: Binding<AIChatMode> {
        Binding(
            get: { viewModel.permission },
            set: { viewModel.setPermission($0) }
        )
    }

    // The level in force, which a floor may have raised above the one stored on the connection.
    private var liveSafeModeLevel: SafeModeLevel {
        DatabaseManager.shared.activeSessions[connection.id]?.safeModeLevel ?? connection.safeModeLevel
    }

    // System buttons through the action styles; Stop is not red, as Xcode's assistant names the pair Submit and Stop.
    @ViewBuilder
    private var sendOrStopButton: some View {
        if viewModel.isStreaming {
            Button {
                viewModel.cancelStream()
            } label: {
                Label(String(localized: "Stop Generating"), systemImage: "stop.fill")
                    .labelStyle(.iconOnly)
            }
            .secondaryActionStyle()
            .help(String(localized: "Stop Generating"))
        } else {
            ChatComposerDraftReader(draft: viewModel.composerDraft) { text in
                let isEmpty = text.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                Button {
                    updateContext()
                    viewModel.sendMessage()
                } label: {
                    Label(String(localized: "Send Message"), systemImage: "arrow.up")
                        .labelStyle(.iconOnly)
                }
                .primaryActionStyle()
                .disabled(isEmpty)
                .help(String(localized: "Send Message"))
            }
        }
    }

    // A 44-character model name made a 339 pt button, 85 pt past a 240 pt pane (macOS 27): the compact row shows the
    // symbol alone, and ViewThatFits takes it whenever the name does not fit.
    @ViewBuilder
    private func modelPicker(compact: Bool) -> some View {
        let providers = aiSettings.value.providers
        if providers.isEmpty {
            EmptyView()
        } else {
            let activeProvider = aiSettings.value.activeProvider
            let selectedProviderId = viewModel.selectedProviderId ?? activeProvider?.id
            let selectedProvider = providers.first(where: { $0.id == selectedProviderId }) ?? activeProvider
            let resolvedModel = viewModel.selectedModel ?? selectedProvider?.model ?? ""
            let label = selectedProvider.map { provider in
                resolvedModel.isEmpty
                    ? provider.displayName
                    : AIChatModelMenu.label(
                        for: resolvedModel,
                        in: viewModel.availableModels[provider.id] ?? []
                    )
            } ?? String(localized: "Select Model")

            Menu {
                ForEach(providers) { provider in
                    modelMenuSection(
                        provider: provider,
                        selectedProviderId: selectedProviderId,
                        selectedModel: resolvedModel
                    )
                }
            } label: {
                if compact {
                    Label(label, systemImage: "cpu")
                        .labelStyle(.iconOnly)
                } else {
                    Text(label)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            .menuStyle(.button)
            .buttonStyle(.borderless)
            .fixedSize()
            .help(String(format: String(localized: "Model: %@"), label))
            .menuAccessibilityLabel(String(localized: "Choose AI provider and model"))
        }
    }

    @ViewBuilder
    private var mentionMenu: some View {
        if let connectionId = viewModel.connection?.id {
            Menu {
                Button {
                    viewModel.attach(.schema(connectionId: connectionId))
                } label: {
                    Label(String(localized: "Schema"), systemImage: "tablecells")
                }
                .disabled(viewModel.tables.isEmpty)

                Menu(String(localized: "Tables")) {
                    ForEach(viewModel.mentionMenuTableNames, id: \.self) { name in
                        Button {
                            viewModel.attach(.table(connectionId: connectionId, name: name))
                        } label: {
                            Text(name)
                        }
                    }
                    if viewModel.hasUnlistedMentionTables {
                        Divider()
                        Text("Type @ in the message to find any other table")
                    }
                }
                .disabled(viewModel.tableMentions.names.isEmpty)

                Button {
                    if let query = currentQuery, !query.isEmpty {
                        viewModel.attach(.currentQuery(text: query))
                    }
                } label: {
                    Label(String(localized: "Current Query"), systemImage: "doc.text")
                }
                .disabled((currentQuery ?? "").isEmpty)

                Button {
                    if let results = queryResults, !results.isEmpty {
                        viewModel.attach(.queryResult(summary: results))
                    }
                } label: {
                    Label(String(localized: "Query Results"), systemImage: "list.bullet.rectangle")
                }
                .disabled((queryResults ?? "").isEmpty)
            } label: {
                Label(String(localized: "Attach context"), systemImage: "at")
                    .labelStyle(.iconOnly)
            }
            .menuStyle(.button)
            .buttonStyle(.borderless)
            .fixedSize()
            .help(String(localized: "Attach context"))
        }
    }

    // Each command's description is the item's second line, which menus show from macOS 14.
    private var slashCommandMenu: some View {
        let customCommands = slashCommandStorage.commands.filter(\.isValid)
        return Menu {
            ForEach(SlashCommand.allCommands) { command in
                Button {
                    updateContext()
                    viewModel.runSlashCommand(command)
                } label: {
                    Text(verbatim: "/\(command.name)")
                    Text(command.description)
                }
            }
            if !customCommands.isEmpty {
                Divider()
                Section(String(localized: "Custom")) {
                    ForEach(customCommands) { command in
                        Button {
                            pick(command)
                        } label: {
                            Text(verbatim: "/\(command.name)")
                            if !command.description.isEmpty {
                                Text(command.description)
                            }
                        }
                    }
                }
            }
        } label: {
            Label(String(localized: "Slash commands"), systemImage: "command")
                .labelStyle(.iconOnly)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .disabled(viewModel.isStreaming)
        .help(String(localized: "Slash commands"))
    }

    // An inline Picker so the menu draws the system checkmark on the current model; a Button label's Image draws nothing.
    @ViewBuilder
    private func modelMenuSection(
        provider: AIProviderConfig,
        selectedProviderId: UUID?,
        selectedModel: String
    ) -> some View {
        let isSelectedProvider = provider.id == selectedProviderId
        let models = AIChatModelMenu.entries(
            listed: viewModel.availableModels[provider.id] ?? [],
            saved: provider.model,
            selected: isSelectedProvider ? selectedModel : nil
        )
        let titles = AIChatModelMenu.titles(for: models)
        let selection = modelSelection(provider: provider, current: isSelectedProvider ? selectedModel : nil)

        if models.count > 1 {
            Section(provider.displayName) {
                Picker(provider.displayName, selection: selection) {
                    ForEach(models) { model in
                        Text(titles[model.id] ?? model.label).tag(Optional(model.id))
                    }
                }
                .pickerStyle(.inline)
                .labelsHidden()
            }
        } else if let single = models.first {
            Picker(provider.displayName, selection: selection) {
                Text("\(provider.displayName) (\(titles[single.id] ?? single.label))").tag(Optional(single.id))
            }
            .pickerStyle(.inline)
            .labelsHidden()
        }
    }

    private func modelSelection(provider: AIProviderConfig, current: String?) -> Binding<String?> {
        Binding(
            get: { current },
            set: { model in
                guard let model else { return }
                viewModel.selectedProviderId = provider.id
                viewModel.selectedModel = model
            }
        )
    }

    private func updateContext() {
        let live = editorSnapshot?()
        viewModel.currentQuery = live.map(\.currentQuery) ?? currentQuery
        viewModel.queryResults = queryResults
        viewModel.editorTarget = live.map(\.target) ?? editorTarget
    }

    private func pick(_ command: CustomSlashCommand) {
        switch CustomSlashCommandPick.resolve(command, draft: viewModel.inputText) {
        case .compose(let text):
            viewModel.inputText = text
            viewModel.composedCustomCommand = command
        case .run:
            updateContext()
            Task { await viewModel.runCustomSlashCommand(command) }
        }
    }

    // MARK: - Mentions

    // What the @ list offers for a typed query: the context items, then tables, then saved queries, each ranked
    // prefix first, then word start, then any match.
    private func mentionCandidates(forQuery query: String) -> [MentionCandidate] {
        let connectionId = connection.id
        var items: [MentionCandidate] = []

        var contextItems: [ContextItem] = [.schema(connectionId: connectionId)]
        if let editorQuery = currentQuery, !editorQuery.isEmpty {
            contextItems.append(.currentQuery(text: editorQuery))
        }
        if let results = queryResults, !results.isEmpty {
            contextItems.append(.queryResult(summary: results))
        }
        for item in contextItems where MentionRank.rank(item.displayLabel, query: query) != nil {
            items.append(MentionCandidate(item: item))
        }

        let tableBudget = max(0, (Self.maxMentionCandidates / 2) - items.count)
        for name in viewModel.tableMentions.names(matching: query, limit: tableBudget) {
            items.append(MentionCandidate(item: .table(connectionId: connectionId, name: name)))
        }

        let savedBudget = max(0, Self.maxMentionCandidates - items.count)
        for favorite in Self.rankedSavedQueries(viewModel.savedQueries, query: query).prefix(savedBudget) {
            items.append(MentionCandidate(item: .savedQuery(id: favorite.id, name: favorite.name)))
        }

        return items
    }

    private static let maxMentionCandidates = 10

    private static func rankedSavedQueries(_ favorites: [SQLFavorite], query: String) -> [SQLFavorite] {
        var ranked: [(favorite: SQLFavorite, rank: Int)] = []
        for favorite in favorites {
            guard let rank = MentionRank.rank(favorite.name, query: query) else { continue }
            ranked.append((favorite, rank))
        }
        ranked.sort { lhs, rhs in
            if lhs.rank != rhs.rank { return lhs.rank < rhs.rank }
            return lhs.favorite.name.localizedStandardCompare(rhs.favorite.name) == .orderedAscending
        }
        return ranked.map(\.favorite)
    }
}

// A new conversation whose first send failed before any message stayed, as when the connection's AI Policy is Never.
private struct AIChatFailureState: View {
    let failure: AIChatFailure

    var body: some View {
        UnavailableStateView {
            Label(String(localized: "The Assistant Couldn’t Answer"), systemImage: "exclamationmark.triangle")
        } description: {
            Text(failure.message)
                .textSelection(.enabled)
        } actions: {
            AIChatFailureRow.Actions(failure: failure)
                .heroControlSize()
        }
    }
}

// Copilot lists no models until its server runs, which starts on first use, not with the panel.
private struct ModelListTrigger: Equatable {
    let sources: [AIModelListSource]
    let savedRevision: Int
    let isCopilotRunning: Bool
}

enum CustomSlashCommandPick: Equatable {
    case run
    case compose(String)

    // A template that reads `{{body}}` would run on an empty body, so the command waits in the composer for it.
    static func resolve(_ command: CustomSlashCommand, draft: String) -> Self {
        guard command.promptTemplate.contains(CustomSlashCommandVariable.body.placeholder) else { return .run }
        let body: String
        if let invocation = SlashCommand.invocation(in: draft),
           invocation.name.caseInsensitiveCompare(command.name) == .orderedSame {
            body = invocation.body
        } else {
            body = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return .compose("/\(command.name) " + body)
    }
}

private struct AdaptiveLabelStyle: LabelStyle {
    let iconOnly: Bool

    func makeBody(configuration: Configuration) -> some View {
        if iconOnly {
            configuration.icon
        } else {
            Label(configuration)
        }
    }
}

private extension LabelStyle where Self == AdaptiveLabelStyle {
    static func adaptive(iconOnly: Bool) -> AdaptiveLabelStyle {
        AdaptiveLabelStyle(iconOnly: iconOnly)
    }
}
