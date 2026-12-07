import SwiftUI

struct AIChatPanelView: View {
    @ObservedObject private var slashCommandStorage = CustomSlashCommandStorage.shared

    let connection: DatabaseConnection
    var currentQuery: String?
    var queryResults: String?
    var editorTarget: AssistantEditorTarget?
    var editorSnapshot: (() -> AssistantEditorSnapshot)?

    @ObservedObject var viewModel: AIChatViewModel
    // A reading measure in the window's content column, where filling it would run a line the whole window wide.
    var contentWidth: ChatContentWidth = .pane
    @ObservedObject private var aiSettings = AppSettingsManager.shared.aiSlice
    @ObservedObject private var copilotService = CopilotService.shared
    @StateObject private var mentionState = MentionPopoverState()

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
                noProviderState
            } else if viewModel.messages.isEmpty {
                emptyState
            } else {
                AIChatTranscriptView(viewModel: viewModel, contentWidth: contentWidth)
            }

            if let error = viewModel.errorMessage {
                Divider()
                errorBanner(error)
            }

            if hasConfiguredProvider {
                inputArea
            } else if !viewModel.messages.isEmpty {
                noProviderFooter
            }
        }
        .environment(\.chatPrimaryPendingToolUseId, primaryPendingToolUseId)
        .environment(\.chatApprovalConnectionName, connection.name)
        .environment(\.chatApprovalSessionId, viewModel.sessionId)
        .onAppear {
            viewModel.connection = connection
            viewModel.trackTableMentions()
        }
        .onChange(of: connection.id) { _ in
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
        .alert(
            String(localized: "Allow AI Access"),
            isPresented: $viewModel.showAIAccessConfirmation
        ) {
            Button(String(localized: "Allow")) {
                viewModel.confirmAIAccess()
            }
            Button(String(localized: "Don't Allow"), role: .cancel) {
                viewModel.denyAIAccess()
            }
        } message: {
            Text(String(localized: "Your database schema and query data will be sent to the AI provider for analysis. Allow for this connection?"))
        }
    }

    private var emptyState: some View {
        EmptyStateView(
            icon: "sparkles",
            title: String(localized: "Ask AI about your database"),
            description: String(localized: "AI responses may be inaccurate")
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // The empty pane and the footer under a transcript say the same thing.
    private static let noProviderTitle = String(localized: "No AI Provider")
    private static let noProviderDetail = String(localized: "Choose an AI provider in Settings to chat.")

    // A transcript outlives the provider that wrote it, so the pane keeps it read-only with a way back.
    private var noProviderFooter: some View {
        VStack(spacing: 0) {
            Divider()
            PaneNoticeBar(severity: .warning, onBar: false) {
                PaneNoticeText(title: Self.noProviderTitle, detail: Self.noProviderDetail)
            } actions: {
                if viewModel.isStreaming {
                    Button(String(localized: "Stop Generating")) {
                        viewModel.cancelStream()
                    }
                }
                Button(String(localized: "Settings…")) {
                    WindowOpener.shared.openSettings(tab: .ai)
                }
            }
            .chatColumn(contentWidth)
            .paneBarBackground()
        }
    }

    private var noProviderState: some View {
        EmptyStateView(
            icon: "sparkles",
            title: Self.noProviderTitle,
            description: Self.noProviderDetail,
            actionTitle: String(localized: "Settings…"),
            action: {
                WindowOpener.shared.openSettings(tab: .ai)
            }
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func errorBanner(_ message: String) -> some View {
        PaneNoticeBar(
            severity: .warning,
            onBar: false,
            dismissLabel: String(localized: "Dismiss error"),
            onDismiss: { viewModel.clearError() }
        ) {
            Text(message)
                .font(.callout)
                .lineLimit(3)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
                .help(message)
        } actions: {
            if viewModel.onDeviceRefusal != nil, let provider = viewModel.fallbackProviderName {
                Button(String(format: String(localized: "Send to %@"), provider)) {
                    viewModel.sendRefusedTurnToProvider()
                }
            }
        }
        // Capped like the transcript, while the bar material spans the pane.
        .chatColumn(contentWidth)
        .paneBarBackground()
    }

    private var inputArea: some View {
        VStack(spacing: 0) {
            Divider()
            VStack(alignment: .leading, spacing: 6) {
                AIChatContextChipStrip(
                    items: viewModel.attachedContext,
                    onRemove: { viewModel.detach($0) }
                )

                if !viewModel.attachedImages.isEmpty {
                    composerImageChipStrip
                }

                let acceptsImages = viewModel.activeProviderSupportsImages
                ChatComposerDraftReader(draft: viewModel.composerDraft) { text in
                    composer(text: text, acceptsImages: acceptsImages)
                }

                HStack(alignment: .center, spacing: 8) {
                    mentionMenu
                    slashCommandMenu
                    permissionMenu
                    modelPicker
                    Spacer(minLength: 0)
                    sendOrStopButton
                }
            }
            // Capped before the padding, so the composer's leading edge lines up with the transcript's first character.
            .chatColumn(contentWidth)
            .padding(8)
        }
    }

    // Built by the draft reader on each keystroke, so it takes what it shows rather than looking it up again.
    private func composer(text: Binding<String>, acceptsImages: Bool) -> some View {
        ChatComposerView(
            text: text,
            placeholder: String(localized: "Ask about your database…"),
            minLines: 1,
            maxLines: 5,
            mentionState: mentionState,
            onTextChange: { text, caret in
                updateMentionState(text: text, caret: caret)
            },
            onSubmit: {
                updateContext()
                viewModel.sendMessage()
            },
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
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(Array(viewModel.attachedImages.enumerated()), id: \.offset) { index, image in
                    AIChatComposerImageChip(input: image) {
                        viewModel.detachImage(at: index)
                    }
                }
            }
            .padding(.horizontal, 2)
        }
    }

    // This conversation's level. The footnotes say what it allows and whether Safe Mode holds it back here.
    private var permissionMenu: some View {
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
            HStack(spacing: 4) {
                Image(systemName: level.symbolName)
                Text(level.displayName)
                    .lineLimit(1)
            }
            .font(.caption)
            .foregroundStyle(.secondary)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .help(cap ?? level.helpText)
        .accessibilityLabel(String(format: String(localized: "Permission: %@"), level.displayName))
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

    @ViewBuilder
    private var sendOrStopButton: some View {
        if viewModel.isStreaming {
            Button {
                viewModel.cancelStream()
            } label: {
                Image(systemName: "stop.circle.fill")
                    .foregroundStyle(.red)
            }
            .buttonStyle(.plain)
            .help(String(localized: "Stop Generating"))
            .accessibilityLabel(String(localized: "Stop Generating"))
        } else {
            ChatComposerDraftReader(draft: viewModel.composerDraft) { text in
                let isEmpty = text.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                Button {
                    updateContext()
                    viewModel.sendMessage()
                } label: {
                    Image(systemName: "arrow.up.circle.fill")
                        .foregroundStyle(isEmpty ? .secondary : Color.accentColor)
                }
                .buttonStyle(.plain)
                .disabled(isEmpty)
                .help(String(localized: "Send Message"))
                .accessibilityLabel(String(localized: "Send Message"))
            }
        }
    }

    // No frame and no .fixedSize(): a 44-character model name held a fixed-size button at 339 pt, 85 pt past a 240 pt pane (macOS 27).
    @ViewBuilder
    private var modelPicker: some View {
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
            let icon = selectedProvider?.icon ?? BrandIcon(slug: nil, fallbackSystemImage: "cpu")

            Menu {
                ForEach(providers) { provider in
                    modelMenuSection(
                        provider: provider,
                        selectedProviderId: selectedProviderId,
                        selectedModel: resolvedModel
                    )
                }
            } label: {
                HStack(spacing: 4) {
                    icon.menuImage(pointSize: 12)
                    Text(label)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel(String(localized: "Choose AI provider and model"))
            }
            .menuStyle(.button)
            .buttonStyle(.borderless)
            .help(String(localized: "Choose AI provider and model"))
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
                Image(systemName: "at")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .accessibilityLabel(String(localized: "Attach context"))
            }
            .menuStyle(.button)
            .buttonStyle(.borderless)
            .fixedSize()
            .help(String(localized: "Attach context"))
        }
    }

    private var slashCommandMenu: some View {
        let customCommands = slashCommandStorage.commands.filter(\.isValid)
        return Menu {
            ForEach(SlashCommand.allCommands) { command in
                Button {
                    updateContext()
                    viewModel.runSlashCommand(command)
                } label: {
                    Text("/\(command.name) (\(command.description))")
                }
            }
            if !customCommands.isEmpty {
                Divider()
                Section(String(localized: "Custom")) {
                    ForEach(customCommands) { command in
                        Button {
                            pick(command)
                        } label: {
                            if command.description.isEmpty {
                                Text("/\(command.name)")
                            } else {
                                Text("/\(command.name) (\(command.description))")
                            }
                        }
                    }
                }
            }
        } label: {
            Image(systemName: "command")
                .font(.caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel(String(localized: "Slash commands"))
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .disabled(viewModel.isStreaming)
        .help(String(localized: "Slash commands"))
    }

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

        if models.count > 1 {
            Section(provider.displayName) {
                ForEach(models) { model in
                    modelButton(
                        provider: provider,
                        model: model,
                        title: titles[model.id] ?? model.label,
                        isSelected: isSelectedProvider && model.id == selectedModel
                    )
                }
            }
        } else if let single = models.first {
            modelButton(
                provider: provider,
                model: single,
                title: titles[single.id] ?? single.label,
                isSelected: isSelectedProvider && single.id == selectedModel,
                showProviderPrefix: true
            )
        }
    }

    private func modelButton(
        provider: AIProviderConfig,
        model: AIModelInfo,
        title: String,
        isSelected: Bool,
        showProviderPrefix: Bool = false
    ) -> some View {
        Button {
            viewModel.selectedProviderId = provider.id
            viewModel.selectedModel = model.id
        } label: {
            HStack {
                Text(showProviderPrefix ? "\(provider.displayName) (\(title))" : title)
                if isSelected {
                    Image(systemName: "checkmark")
                }
            }
        }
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

    private func updateMentionState(text: String, caret: Int) {
        guard let match = MentionDetector.detect(in: text, caret: caret) else {
            mentionState.reset()
            return
        }
        let candidates = mentionCandidates(forQuery: match.query)
        guard !candidates.isEmpty else {
            mentionState.reset()
            return
        }
        let queryChanged = match.query != mentionState.query
        mentionState.candidates = candidates
        mentionState.query = match.query
        mentionState.anchorRange = match.range
        if queryChanged {
            mentionState.selectedIndex = 0
        } else {
            mentionState.clampSelection()
        }
        mentionState.isVisible = true
    }

    private func mentionCandidates(forQuery query: String) -> [MentionCandidate] {
        let connectionId = connection.id
        var items: [MentionCandidate] = []

        let schemaItem = ContextItem.schema(connectionId: connectionId)
        if matchesQuery(schemaItem.displayLabel, query) {
            items.append(MentionCandidate(item: schemaItem))
        }

        if let editorQuery = currentQuery, !editorQuery.isEmpty {
            let item = ContextItem.currentQuery(text: editorQuery)
            if matchesQuery(item.displayLabel, query) {
                items.append(MentionCandidate(item: item))
            }
        }

        if let results = queryResults, !results.isEmpty {
            let item = ContextItem.queryResult(summary: results)
            if matchesQuery(item.displayLabel, query) {
                items.append(MentionCandidate(item: item))
            }
        }

        let tableBudget = max(0, (Self.maxMentionCandidates / 2) - items.count)
        for name in viewModel.tableMentions.names(matching: query, limit: tableBudget) {
            items.append(MentionCandidate(
                item: .table(connectionId: connectionId, name: name)
            ))
        }

        let savedBudget = max(0, Self.maxMentionCandidates - items.count)
        let matchingSavedQueries = viewModel.savedQueries
            .filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) }
            .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            .prefix(savedBudget)
        for favorite in matchingSavedQueries {
            items.append(MentionCandidate(
                item: .savedQuery(id: favorite.id, name: favorite.name)
            ))
        }

        return items
    }

    private static let maxMentionCandidates = 10

    private func matchesQuery(_ label: String, _ query: String) -> Bool {
        query.isEmpty || label.localizedCaseInsensitiveContains(query)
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
