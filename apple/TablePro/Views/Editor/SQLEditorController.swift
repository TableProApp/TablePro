import AppKit
import Combine
import SwiftUI
import TableProEditorKit
import TableProGrammars
import TableProPluginKit
import TableProSQLGrammar
import TableProTextEngine

struct SQLEditorInput {
    var text: Binding<String>
    var cursorPositions: Binding<[CursorPosition]>
    var schemaProvider: SQLSchemaProvider?
    var databaseType: DatabaseType?
    var databaseScope: DatabaseScope?
    var connectionId: UUID?
    var tabID: UUID?
    var undoHistories: EditorUndoHistories?
    var sourceFileURL: URL?
    var claimFocusOnAppear = false
    // Called once the editor latched a focus claim, so the owner clears its one-shot intent.
    var onFocusClaimed: (() -> Void)?
    var restoredCursorRange: NSRange?
    var pendingStatementJump: StatementJump?
    var onStatementJumpHandled: (() -> Void)?
    var restoredFoldRanges: [Range<Int>]?
    var onFoldRangesChanged: (([Range<Int>]) -> Void)?
    var onCloseTab: (() -> Void)?
    var onExecuteQuery: (() -> Void)?
    var onSelectTab: ((Int) -> Void)?
    var onSelectAdjacentTab: ((Int) -> Void)?
    var tabCount: (() -> Int)?
    var onRunStatement: ((String, Int) -> Bool)?
    // A tab runs one thing at a time, so the gutter's run controls go dim for the length of a query.
    var isExecuting = false
    // The context menu's Run and Explain, aimed at the click; nil Explain hides it on an engine with no plan.
    var canRunQuery: (() -> Bool)?
    var onRunTarget: ((AIQueryTarget) -> Void)?
    var onExplainTarget: ((AIQueryTarget) -> Void)?
    var currentAIAvailability: (() -> AIQueryActionAvailability)?
    var onAIAction: ((AIQueryAction, AIQueryTarget) -> Void)?
    var onSaveAsFavorite: ((String) -> Void)?
    var onShareQuery: ((String) -> Void)?
    var liveQueries: LiveQueries?
    var livePersonName: (@MainActor (String) -> String)?
}

// AppKit, so no SwiftUI host wraps the editor: each one made the window lay out every hosting view as the editor went in.
@MainActor
final class SQLEditorController {
    let coordinator = SQLEditorCoordinator()
    var onVimModeChange: ((VimMode) -> Void)?

    private let completionAdapter = QueryCompletionAdapter(schemaProvider: nil, databaseType: nil)
    private var host: SourceEditorHost?
    private var input: SQLEditorInput
    private var configuration = SQLEditorController.makeConfiguration()
    private var completionProfile: QueryCompletionProfile?
    private var observedProfileRevision = 0
    private var profileRequest: CompletionProfileRequest?
    private var profileTask: Task<Void, Never>?
    private var revisionSubscription: AnyCancellable?
    private var favoritesCancellables: Set<AnyCancellable> = []
    private var pendingCaret: [CursorPosition]?
    private var cancellables: Set<AnyCancellable> = []
    private var live: (session: LiveQuerySession, editor: LiveEditorAdapter)?
    private var liveSubscription: AnyCancellable?
    private var isTornDown = false
    // One instance, because `SourceEditor` keeps the provider it was created with and a new grammar has to reach it.
    private lazy var foldProvider: LineFoldProvider? = FoldProviderResolver.provider(
        for: input.databaseType ?? .mysql,
        grammar: coordinator.lexicalGrammar
    )

    var textViewController: TextViewController {
        guard let host else { preconditionFailure("SQLEditorController used before init finished") }
        return host.controller
    }

    init(input: SQLEditorInput) {
        self.input = input
        applyInput(input)
        let host = SourceEditorHost { state in self.makeEditor(state: state) }
        host.onStateChange = { [weak self] old, new in self?.editorStateDidChange(from: old, to: new) }
        host.controller.documentCache = input.undoHistories?.documents
        self.host = host

        let view = host.controller.view
        view.setAccessibilityElement(true)
        view.setAccessibilityRole(.group)
        view.setAccessibilityLabel(String(localized: "SQL query editor"))
        view.setAccessibilityIdentifier("sql-editor-textview")
        restoreTabHistory(of: input)

        observeEditorSettings()
        observeVimMode()
        observeSessionChanges()
        completionAdapter.statementLocator = { [weak coordinator] text, offset, storage, grammar in
            await coordinator?.completionStatement(at: offset, in: text, storage: storage, grammar: grammar)
        }
        configureCompletion()
        setupFavoritesObserver()
        subscribeToCompletionRevision()
        resolveCompletionProfileIfNeeded()
        // At once, before another key can change the text of a tab that just joined.
        liveSubscription = input.liveQueries?.sessionsChanged.sink { [weak self] in self?.showLiveQuery() }
        showLiveQuery()
    }

    func apply(_ newInput: SQLEditorInput) {
        guard !isTornDown else { return }
        let old = input
        let switchesTab = newInput.tabID != old.tabID
        if switchesTab {
            hideLiveQuery(pendingTo: old.text)
            saveTabHistory(of: old)
        }
        input = newInput
        applyInput(newInput)
        textViewController.documentCache = newInput.undoHistories?.documents
        pushEditor()
        if switchesTab {
            restoreSelection(from: restoreTabHistory(of: newInput), orRestoredRange: newInput.restoredCursorRange)
            showLiveQuery()
        }

        if newInput.pendingStatementJump != old.pendingStatementJump, let jump = newInput.pendingStatementJump {
            if jump.selectsStatement {
                coordinator.selectStatement(jump.anchor)
            } else {
                coordinator.jumpToStatement(jump.anchor)
            }
            newInput.onStatementJumpHandled?()
        }
        if newInput.tabID != old.tabID {
            pendingCaret = nil
            coordinator.repointFolds(to: newInput.restoredFoldRanges)
        }
        if newInput.connectionId != old.connectionId {
            configureCompletion()
            setupFavoritesObserver()
        }
        // Otherwise completion keeps the old database's provider until the profile resolves, which can queue behind a query.
        if newInput.databaseScope != old.databaseScope {
            completionProfile = nil
            configureCompletion()
            subscribeToCompletionRevision()
        }
        resolveCompletionProfileIfNeeded()
    }

    // Runs when the query tab area goes away for good, never when it only leaves the window.
    func teardown() {
        guard !isTornDown else { return }
        isTornDown = true
        liveSubscription = nil
        hideLiveQuery(pendingTo: input.text)
        saveTabHistory(of: input)
        profileTask?.cancel()
        profileTask = nil
        revisionSubscription = nil
        favoritesCancellables.removeAll()
        cancellables.removeAll()
        host?.dismantle()
    }

    private func showLiveQuery() {
        let session = input.liveQueries?.session(for: input.tabID)
        guard session !== live?.session else { return }
        live?.editor.remove()
        live = nil
        guard let session else { return }
        let editor = LiveEditorAdapter(
            controller: textViewController, session: session, nameOf: input.livePersonName ?? { $0 }
        )
        live = (session, editor)
        coordinator.liveEditor = editor
        session.show(in: editor)
    }

    // A tab edited together takes its text from the session, which has every key.
    private func hideLiveQuery(pendingTo binding: Binding<String>) {
        guard let live else {
            handOverPendingText(to: binding)
            return
        }
        _ = host?.takePendingTextWriteback()
        live.session.hide()
        live.editor.remove()
        self.live = nil
    }

    // Late keys arrive inside a SwiftUI update, where writing the tab would publish mid-update, so they land next turn.
    private func handOverPendingText(to binding: Binding<String>) {
        guard let text = host?.takePendingTextWriteback() else { return }
        Task { @MainActor in binding.wrappedValue = text }
    }

    // One editor serves every query tab, and handing it another tab's text clears its history and Vim marks and
    // leaves the outgoing tab's selection and scroll on it.
    private func saveTabHistory(of input: SQLEditorInput) {
        guard let tabID = input.tabID, let histories = input.undoHistories else { return }
        let undo = textViewController.takeUndoHistory()
        histories.store(EditorTabHistory(
            text: undo?.text ?? textViewController.textView.string,
            undo: undo,
            vimMarks: coordinator.vimDocumentMarks,
            selection: textViewController.cursorPositions.map(\.range),
            scrollPosition: textViewController.scrollPosition
        ), for: tabID)
    }

    // A tab whose text changed while it was away gets none of it back.
    @discardableResult
    private func restoreTabHistory(of input: SQLEditorInput) -> EditorTabHistory? {
        guard let tabID = input.tabID, let saved = input.undoHistories?.take(for: tabID) else { return nil }
        let matches = saved.undo.map { textViewController.restoreUndoHistory($0) }
            ?? (saved.text as NSString).isEqual(to: textViewController.textView.string)
        guard matches else { return nil }
        if let vimMarks = saved.vimMarks {
            coordinator.restoreVimDocumentMarks(vimMarks)
        }
        return saved
    }

    // A tab shown here before gets back its own selection and scroll; any other starts at its saved caret or the top.
    private func restoreSelection(from history: EditorTabHistory?, orRestoredRange restoredRange: NSRange?) {
        let controller = textViewController
        // The frame still has the outgoing document's height until the next layout pass, which would clamp the scroll.
        controller.textView.updateFrameIfNeeded()
        if let history {
            let selection = history.selection.isEmpty ? [NSRange(location: 0, length: 0)] : history.selection
            controller.setCursorPositions(selection.map { CursorPosition(range: $0) })
            controller.scrollPosition = history.scrollPosition
            return
        }
        controller.scrollPosition = .zero
        let length = controller.textView.textStorage.length
        let caret = (restoredRange ?? NSRange(location: 0, length: 0)).clampedToTextLength(length)
        controller.setCursorPositions([CursorPosition(range: caret)], scrollToVisible: restoredRange != nil)
    }

    private func applyInput(_ input: SQLEditorInput) {
        coordinator.onCloseTab = input.onCloseTab
        coordinator.onExecuteQuery = input.onExecuteQuery
        coordinator.onSelectTab = input.onSelectTab
        coordinator.onSelectAdjacentTab = input.onSelectAdjacentTab
        coordinator.tabCount = input.tabCount
        coordinator.onRunStatement = input.onRunStatement
        coordinator.canRunQuery = input.canRunQuery
        coordinator.onRunTarget = input.onRunTarget
        coordinator.onExplainTarget = input.onExplainTarget
        coordinator.setStatementRunControlsEnabled(!input.isExecuting)
        coordinator.setStatementHighlightEnabled(AppSettingsManager.shared.editor.highlightCurrentStatement)
        coordinator.currentAIAvailability = input.currentAIAvailability
        coordinator.onAIAction = input.onAIAction
        coordinator.onSaveAsFavorite = input.onSaveAsFavorite
        coordinator.onShareQuery = input.onShareQuery
        coordinator.schemaProvider = input.schemaProvider
        coordinator.databaseScope = input.databaseScope
        coordinator.databaseType = input.databaseType
        coordinator.tabID = input.tabID
        coordinator.connectionId = input.connectionId
        coordinator.sourceFileURL = input.sourceFileURL
        if input.claimFocusOnAppear {
            coordinator.scheduleEditorFocusClaim()
            input.onFocusClaimed?()
        }
        if let restoredCursorRange = input.restoredCursorRange {
            coordinator.scheduleCursorRestore(restoredCursorRange)
        }
        if let restoredFoldRanges = input.restoredFoldRanges {
            coordinator.scheduleFoldRestore(restoredFoldRanges)
        }
        // Also on every run's start and end, which is when a `SET` can have changed a session flag.
        refreshSessionGrammar()
    }

    // KingbaseES in Oracle mode, MySQL under NO_BACKSLASH_ESCAPES or PostgreSQL without standard_conforming_strings lex differently.
    private func refreshSessionGrammar() {
        guard let databaseType = input.databaseType else { return }
        let grammar: SQLLexicalGrammar
        if let scope = input.databaseScope {
            grammar = SQLLexicalResolver.executionGrammar(for: databaseType, scope: scope)
        } else if let connectionId = input.connectionId {
            grammar = SQLLexicalResolver.executionGrammar(for: databaseType, connectionId: connectionId)
        } else {
            grammar = databaseType.lexicalGrammar
        }
        guard grammar != coordinator.sessionGrammar else { return }
        coordinator.setSessionGrammar(grammar)
        (foldProvider as? SQLLineFoldProvider)?.grammar = grammar
        configureCompletion()
    }

    private func observeSessionChanges() {
        AppEvents.shared.connectionStatusChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] change in
                guard let self, !self.isTornDown, change.connectionId == self.input.connectionId else { return }
                self.refreshSessionGrammar()
            }
            .store(in: &cancellables)
    }

    private func makeEditor(state: Binding<SourceEditorState>) -> SourceEditor {
        let databaseType = input.databaseType ?? .mysql
        let text = Binding<String>(
            get: { [weak self] in self?.input.text.wrappedValue ?? "" },
            set: { [weak self] newValue in
                self?.input.text.wrappedValue = newValue
                self?.passPendingCaretOn()
            }
        )
        return SourceEditor(
            text,
            language: PluginManager.shared.editorLanguage(for: databaseType).treeSitterLanguage,
            configuration: configuration,
            state: state,
            foldProvider: foldProvider,
            coordinators: [coordinator],
            completionDelegate: completionAdapter,
            documentID: input.tabID.map { AnyHashable($0) }
        )
    }

    private func pushEditor() {
        host?.update { state in self.makeEditor(state: state) }
    }

    private func editorStateDidChange(from old: SourceEditorState, to new: SourceEditorState) {
        if new.cursorPositions != old.cursorPositions, let positions = new.cursorPositions {
            pendingCaret = positions
            passPendingCaretOn()
        }
        if new.collapsedFoldRanges != old.collapsedFoldRanges {
            input.onFoldRangesChanged?(new.collapsedFoldRanges ?? [])
        }
    }

    // The caret arrives before its text, so it waits; one from a document the binding does not hold is dropped.
    private func passPendingCaretOn() {
        guard let positions = pendingCaret else { return }
        let editorLength = textViewController.textView.textStorage.length
        guard editorLength == (input.text.wrappedValue as NSString).length else { return }
        pendingCaret = nil
        input.cursorPositions.wrappedValue = positions
    }

    private func observeEditorSettings() {
        // The slice publishes before the value is stored; the theme reads the stored settings too.
        AppSettingsManager.shared.editorSlice.publisher
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { [weak self] editor in
                guard let self else { return }
                self.coordinator.setStatementHighlightEnabled(editor.highlightCurrentStatement)
                self.reloadConfiguration()
            }
            .store(in: &cancellables)
        AppEvents.shared.accessibilityTextSizeChanged
            .sink { [weak self] _ in self?.reloadConfiguration() }
            .store(in: &cancellables)
        AppEvents.shared.themeChanged
            .sink { [weak self] _ in self?.reloadConfiguration() }
            .store(in: &cancellables)
    }

    private func reloadConfiguration() {
        guard !isTornDown else { return }
        configuration = Self.makeConfiguration()
        pushEditor()
    }

    private func observeVimMode() {
        coordinator.$vimMode
            .dropFirst()
            .removeDuplicates()
            .sink { [weak self] mode in self?.onVimModeChange?(mode) }
            .store(in: &cancellables)
    }

    private static func makeConfiguration() -> SourceEditorConfiguration {
        SourceEditorConfiguration(
            appearance: .init(
                theme: ThemeEngine.shared.makeEditorTheme(),
                font: ThemeEngine.shared.editorFonts.font,
                wrapLines: AppSettingsManager.shared.editor.wordWrap,
                tabWidth: AppSettingsManager.shared.editor.clampedTabWidth
            ),
            behavior: .init(
                indentOption: .spaces(count: AppSettingsManager.shared.editor.clampedTabWidth)
            ),
            layout: .init(
                contentInsets: NSEdgeInsets(top: 0, left: 0, bottom: 8, right: 0)
            ),
            peripherals: EditorPeripherals.editor(
                lineNumbers: AppSettingsManager.shared.editor.showLineNumbers,
                folding: AppSettingsManager.shared.editor.codeFoldingEnabled,
                statementRunControls: AppSettingsManager.shared.editor.showStatementRunControls,
                invisibleCharacters: AppSettingsManager.shared.editor.showInvisibleCharacters
            )
        )
    }

    // The only place completion is configured: doing it elsewhere without a profile reverted the dialect the resolver set.
    private func configureCompletion() {
        completionAdapter.configure(
            schemaProvider: input.schemaProvider,
            databaseType: input.databaseType,
            profile: completionProfile,
            connectionId: input.connectionId,
            grammar: coordinator.sessionGrammar
        )
    }

    // This scope's box, not the registry, which publishes on every fetch and would resolve again while the user types.
    private func subscribeToCompletionRevision() {
        revisionSubscription = nil
        guard let scope = input.databaseScope else { return }
        revisionSubscription = QueryCompletionProfileRegistry.shared.revisionBox(for: scope).$revision
            .sink { [weak self] revision in
                guard let self else { return }
                self.observedProfileRevision = revision
                self.resolveCompletionProfileIfNeeded()
            }
    }

    private var completionProfileRequest: CompletionProfileRequest? {
        guard let databaseScope = input.databaseScope, let databaseType = input.databaseType else { return nil }
        return CompletionProfileRequest(
            scope: databaseScope,
            databaseType: databaseType,
            profileRevision: observedProfileRevision
        )
    }

    // The revision is part of the request, so an invalidation of this scope restarts the resolution.
    private func resolveCompletionProfileIfNeeded() {
        let request = completionProfileRequest
        guard request != profileRequest, !isTornDown else { return }
        profileRequest = request
        profileTask?.cancel()
        guard let request else {
            profileTask = nil
            return
        }
        profileTask = Task { [weak self] in
            let profile = await QueryCompletionProfileRegistry.shared.profile(
                for: request.scope,
                databaseType: request.databaseType
            )
            guard !Task.isCancelled, let self else { return }
            self.completionProfile = profile
            self.configureCompletion()
        }
    }

    private func setupFavoritesObserver() {
        favoritesCancellables.removeAll()
        refreshFavoriteKeywords()
        let adapter = completionAdapter
        let connId = input.connectionId
        let refresh: () -> Void = {
            Task { @MainActor in
                let keywords = await SQLFavoriteManager.shared.fetchKeywordMap(connectionId: connId)
                adapter.updateFavoriteKeywords(keywords)
            }
        }
        AppEvents.shared.sqlFavoritesDidUpdate
            .receive(on: RunLoop.main)
            .sink { payload in
                guard payload == nil || payload == connId else { return }
                refresh()
            }
            .store(in: &favoritesCancellables)
        AppEvents.shared.linkedSQLFoldersDidUpdate
            .receive(on: RunLoop.main)
            .sink { payload in
                guard payload == nil || payload == connId else { return }
                refresh()
            }
            .store(in: &favoritesCancellables)
    }

    private func refreshFavoriteKeywords() {
        let connId = input.connectionId
        let adapter = completionAdapter
        Task { @MainActor in
            let keywords = await SQLFavoriteManager.shared.fetchKeywordMap(connectionId: connId)
            adapter.updateFavoriteKeywords(keywords)
        }
    }
}

private struct CompletionProfileRequest: Hashable {
    let scope: DatabaseScope
    let databaseType: DatabaseType
    let profileRevision: Int
}
