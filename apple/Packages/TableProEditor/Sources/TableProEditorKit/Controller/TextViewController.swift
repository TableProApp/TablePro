//
//  TextViewController.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 6/25/23.
//

import AppKit
import Combine
import SwiftUI
import TableProGrammars
import TableProTextEngine
import TextFormation

/// # TextViewController
/// 
/// A view controller class for managing a source editor. Uses ``TableProTextEngine/TextView`` for input and rendering,
/// tree-sitter for syntax highlighting, and TextFormation for live editing completions.
public class TextViewController: NSViewController {
    public static let cursorPositionUpdatedNotification: Notification.Name = .init("TextViewController.cursorPositionNotification")
    public static let scrollPositionDidUpdateNotification: Notification.Name = .init("TextViewController.scrollPositionDidUpdateNotification")

    // MARK: - Views and Child VCs

    weak var findViewController: FindViewController?

    public internal(set) var scrollView: SourceEditorScrollView!
    public internal(set) var textView: TextView!
    var gutterView: GutterView!
    let backgroundView = SourceEditorBackgroundView()

    /// Middleman between the text view to our invisible characters config, with knowledge of things like the
    ///  /// user's theme and indent option to help correctly draw invisible character placeholders.
    var invisibleCharactersCoordinator: InvisibleCharactersCoordinator

    var editorUndoManager: CEUndoManager!
    var systemAppearance: NSAppearance.Name?

    var localEventMonitor: Any?
    var isPostingCursorNotification: Bool = false

    /// A default `NSParagraphStyle` with a set `lineHeight`
    lazy var paragraphStyle: NSMutableParagraphStyle = generateParagraphStyle()

    var suggestionTriggerModel = SuggestionTriggerCharacterModel()

    // MARK: - Public Variables

    /// Passthrough value for the `textView`s string
    public var text: String {
        get {
            textView.string
        }
        set {
            self.setText(newValue)
        }
    }

    /// The associated `CodeLanguage`
    public var language: CodeLanguage {
        didSet {
            highlighter?.setLanguage(language: language)
            setUpTextFormation()
            // Another grammar highlights the text with other bold and italic runs, so the widths measured under the
            // old one no longer hold.
            if oldValue.id != language.id {
                textView?.layoutManager?.invalidateLineWidths()
            }
        }
    }

    /// The configuration for the editor, when updated will automatically update the controller to reflect the new
    /// configuration.
    public var configuration: SourceEditorConfiguration {
        didSet {
            configuration.didSetOnController(controller: self, oldConfig: oldValue)
        }
    }

    /// The current cursors' positions ordered by the location of the cursor.
    public internal(set) var cursorPositions: [CursorPosition] = []

    /// The provided highlight provider.
    public var highlightProviders: [HighlightProviding]

    /// A delegate object that can respond to requests for completion items, filtering completion items, and triggering
    /// the suggestion window. See ``CodeSuggestionDelegate``.
    /// - Note: The ``TextViewController`` keeps only a `weak` reference to this object. To function properly, ensure a
    ///         strong reference to the delegate is kept *outside* of this variable.
    public weak var completionDelegate: CodeSuggestionDelegate?

    public var breakpointLines: Set<Int> = [] {
        didSet {
            guard breakpointLines != oldValue else { return }
            breakpointLinesDidChange()
        }
    }

    public var executionLine: Int? {
        didSet {
            guard executionLine != oldValue else { return }
            executionLineDidChange()
        }
    }

    public var onBreakpointToggle: ((Int) -> Void)?

    // MARK: - Config Helpers

    /// The font to use in the `textView`
    public var font: NSFont { configuration.appearance.font }

    /// The  ``EditorTheme`` used for highlighting.
    public var theme: EditorTheme { configuration.appearance.theme }

    /// The visual width of tab characters in the text view measured in number of spaces.
    public var tabWidth: Int { configuration.appearance.tabWidth }

    /// The behavior to use when the tab key is pressed.
    public var indentOption: IndentOption { configuration.behavior.indentOption }

    /// A multiplier for setting the line height. Defaults to `1.0`
    public var lineHeightMultiple: CGFloat { configuration.appearance.lineHeightMultiple }

    /// Whether lines wrap to the width of the editor
    public var wrapLines: Bool { configuration.appearance.wrapLines }

    /// The editorOverscroll to use for the textView over scroll
    ///
    /// Measured in a percentage of the view's total height, meaning a `0.3` value will result in overscroll
    /// of 1/3 of the view.
    public var editorOverscroll: CGFloat { configuration.layout.editorOverscroll }

    /// Whether the code editor should use the theme background color or be transparent
    public var useThemeBackground: Bool { configuration.appearance.useThemeBackground }

    /// Optional insets to offset the text view and find panel in the scroll view by.
    public var contentInsets: NSEdgeInsets? { configuration.layout.contentInsets }

    /// An additional amount to inset text by. Horizontal values are ignored.
    ///
    /// This value does not affect decorations like the find panel, but affects things that are relative to text, such
    /// as line numbers and of course the text itself.
    public var additionalTextInsets: NSEdgeInsets? { configuration.layout.additionalTextInsets }

    /// Whether or not text view is editable by user
    public var isEditable: Bool { configuration.behavior.isEditable }

    /// Whether or not text view is selectable by user
    public var isSelectable: Bool { configuration.behavior.isSelectable }

    /// A multiplier that determines the amount of space between characters. `1.0` indicates no space,
    /// `2.0` indicates one character of space between other characters.
    public var letterSpacing: Double { configuration.appearance.letterSpacing }

    /// The type of highlight to use when highlighting bracket pairs. Leave as `nil` to disable highlighting.
    public var bracketPairEmphasis: BracketPairEmphasis? { configuration.appearance.bracketPairEmphasis }

    /// If true, uses the system cursor on macOS 14 or greater.
    public var useSystemCursor: Bool { configuration.appearance.useSystemCursor }

    /// Toggle the visibility of the gutter view in the editor.
    public var showGutter: Bool { configuration.peripherals.showGutter }

    /// Configuration for drawing invisible characters.
    ///
    /// See ``InvisibleCharactersConfiguration`` for more details.
    public var invisibleCharactersConfiguration: InvisibleCharactersConfiguration {
        configuration.peripherals.invisibleCharactersConfiguration
    }

    /// Indicates characters that the user may not have meant to insert, such as a zero-width space: `(0x200D)` or a
    /// non-standard quote character: `“ (0x201C)`.
    public var warningCharacters: Set<UInt16> { configuration.peripherals.warningCharacters }

    // MARK: - Internal Variables

    var textCoordinators: [WeakCoordinator] = []

    var highlighter: Highlighter?

    /// The tree sitter client managed by the source editor.
    ///
    /// This will be `nil` if another highlighter provider is passed to the source editor.
    public internal(set) var treeSitterClient: TreeSitterClient?

    /// Where a document goes while another is shown, so showing it again rebuilds nothing. `nil` keeps none.
    public var documentCache: EditorDocumentCache?

    var foldProvider: LineFoldProvider

    /// Filters used when applying edits..
    var textFilters: [TextFormation.Filter] = []
    var isApplyingUnfilteredEdits = false

    // Whether the edit in flight removes a line break, read before the text it removes is gone.
    var pendingEditRemovesLineBreak = false

    var cancellables = Set<AnyCancellable>()

    var snippetSession: SnippetSession?
    var snippetChoicePresenter: SnippetChoicePresenter = SnippetChoiceMenu.present
    var snippetChoiceGeneration = 0

    var executionLineNeedsReveal = false

    /// The width of the view floating along the editor's leading edge: the gutter.
    /// ``SourceEditorScrollView`` reserves it so the text scrolls clear of it.
    var floatingSubviewInsets: HorizontalEdgeInsets {
        HorizontalEdgeInsets(left: showGutter ? gutterView.frame.width : 0.0, right: 0.0)
    }

    /// Where the editor is scrolled, measured horizontally from where the text starts rather than from the gutter.
    ///
    /// The gutter's width is reserved on the clip view, so the clip view's own origin moves whenever the gutter shows,
    /// hides or gains a digit. This is the position ``SourceEditorState`` records and restores, so a saved position
    /// means the same text regardless.
    public var scrollPosition: CGPoint {
        get {
            let origin = scrollView.contentView.bounds.origin
            return CGPoint(x: origin.x + scrollView.floatingSubviewInsets.left, y: origin.y)
        }
        set {
            // The document is only as wide as the lines laid out so far, so the lines at the new vertical position are
            // laid out before the horizontal position is applied, or it would be clamped to a width they have not
            // reported yet.
            textView.scroll(CGPoint(x: scrollView.contentView.bounds.minX, y: newValue.y))
            textView.layoutManager.layoutLines()
            textView.scroll(CGPoint(x: newValue.x - scrollView.floatingSubviewInsets.left, y: newValue.y))
            scrollView.reflectScrolledClipView(scrollView.contentView)
        }
    }

    // MARK: Init

    public init(
        string: String,
        language: CodeLanguage,
        configuration: SourceEditorConfiguration,
        cursorPositions: [CursorPosition],
        highlightProviders: [HighlightProviding] = [TreeSitterClient()],
        foldProvider: LineFoldProvider? = nil,
        undoManager: CEUndoManager? = nil,
        coordinators: [TextViewCoordinator] = [],
        completionDelegate: CodeSuggestionDelegate? = nil
    ) {
        self.language = language
        self.configuration = configuration
        self.cursorPositions = cursorPositions
        self.highlightProviders = highlightProviders
        self.foldProvider = foldProvider ?? LineIndentationFoldProvider()
        self.editorUndoManager = undoManager
        self.invisibleCharactersCoordinator = InvisibleCharactersCoordinator(configuration: configuration)
        self.completionDelegate = completionDelegate

        super.init(nibName: nil, bundle: nil)

        suggestionTriggerModel.controller = self

        if let idx = highlightProviders.firstIndex(where: { $0 is TreeSitterClient }),
           let client = highlightProviders[idx] as? TreeSitterClient {
            self.treeSitterClient = client
        }

        self.textView = SourceEditorTextView(
            string: string,
            font: font,
            textColor: theme.text.color,
            lineHeightMultiplier: lineHeightMultiple,
            wrapLines: wrapLines,
            isEditable: isEditable,
            isSelectable: isSelectable,
            letterSpacing: letterSpacing,
            useSystemCursor: useSystemCursor,
            delegate: self
        )

        textView.layoutManager.invisibleCharacterDelegate = invisibleCharactersCoordinator

        coordinators.forEach {
            $0.prepareCoordinator(controller: self)
        }
        self.textCoordinators = coordinators.map { WeakCoordinator($0) }
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    /// Set the contents of the editor.
    /// - Parameter text: The new contents of the editor.
    public func setText(_ text: String) {
        replaceDocument(with: NSTextStorage(string: text), lines: nil, parse: nil)
    }

    /// Shows another document, as ``setText(_:)`` does.
    ///
    /// With a ``documentCache``, the outgoing document keeps its storage, lines and parse there under `outgoing`, and
    /// an incoming one kept under `id` that still holds `text` comes back with none of them rebuilt.
    /// - Parameters:
    ///   - text: The incoming document's text.
    ///   - id: The incoming document, or `nil` when the owner names none.
    ///   - outgoing: The document shown until now, or `nil` when it was not named.
    public func showDocument(_ text: String, id: AnyHashable?, replacing outgoing: AnyHashable?) {
        guard let documentCache, let textView, let storage = textView.textStorage else {
            setText(text)
            return
        }
        // Taken before the outgoing one is kept, which could otherwise push it out of the cache.
        let incoming = id.flatMap { documentCache.take($0) }
        if let outgoing {
            let parse = treeSitterClient?.park(storage: storage)
            let lines = textView.layoutManager.detachLines()
            // Nothing edits a parked storage, and an edit reaching this view's delegates would corrupt the shown one.
            storage.delegate = nil
            documentCache.store(
                EditorDocument(
                    storage: storage,
                    lines: lines,
                    parse: parse,
                    typingAttributes: textView.typingAttributes
                ),
                for: outgoing
            )
        }
        guard let document = incoming, document.matches(text, typingAttributes: textView.typingAttributes) else {
            setText(text)
            return
        }
        replaceDocument(with: document.storage, lines: document.lines, parse: document.parse)
    }

    private func replaceDocument(
        with storage: NSTextStorage,
        lines: TextLayoutManager.DetachedLines?,
        parse: TreeSitterClient.ParkedParse?
    ) {
        endSnippetSession()
        // A pending off-main find search holds offsets into the storage about to be replaced. Cancel it synchronously
        // before the swap so its completion cannot publish them into the new storage; the deferred
        // `documentDidReplace` below re-searches. `cancelResearch` publishes nothing, so it is safe inside the update.
        findViewController?.viewModel.cancelResearch()
        self.textView.setTextStorage(storage, adopting: lines)
        // Before the highlighter is set up, which sets up the client with this storage.
        self.treeSitterClient?.adopt(parse)
        self.foldModel?.documentDidReplace()
        self.setUpHighlighter()
        self.gutterView.setNeedsDisplay(self.gutterView.frame)
        for coordinator in textCoordinators.values() {
            coordinator.textViewDidReplaceDocument(controller: self)
        }
        revealExecutionLineIfNeeded()
        // Deferred because the binding replaces the document from inside a SwiftUI update, where the find panel's
        // model must not publish.
        DispatchQueue.main.async { [weak findViewController] in
            findViewController?.viewModel.documentDidReplace()
        }
    }

    /// Release the caches an editor can rebuild (tree-sitter, highlighter, coordinators, observers)
    /// without waiting for deinit. Called from ``SourceEditor/dismantleNSViewController(_:coordinator:)``
    /// when SwiftUI removes the editor for good.
    ///
    /// It frees caches only. The text storage is the document, not a cache, and nothing here
    /// rebuilds it: `setUpHighlighter` and `setUpKeyBindings` run in `loadView` alone, so a
    /// controller that survives this call has no highlighting and no key bindings for the rest of
    /// its life. Discarding the text here blanked the editor whenever the call was reached on a
    /// controller that came back.
    public func releaseHeavyState() {
        foldModel?.destroy()
        if let highlighter {
            textView?.removeStorageDelegate(highlighter)
        }
        highlighter = nil
        treeSitterClient = nil
        highlightProviders.removeAll()
        // Don't call textCoordinators.destroy() here. The caller may already be a coordinator,
        // so calling back into destroy() causes infinite recursion.
        textCoordinators.removeAll()
        cancellables.forEach { $0.cancel() }
        cancellables.removeAll()
        if let localEventMonitor {
            NSEvent.removeMonitor(localEventMonitor)
        }
        localEventMonitor = nil
    }

    deinit {
        if let highlighter {
            textView?.removeStorageDelegate(highlighter)
        }
        highlighter = nil
        highlightProviders.removeAll()
        textCoordinators.values().forEach {
            $0.destroy()
        }
        textCoordinators.removeAll()
        NotificationCenter.default.removeObserver(self)
        cancellables.forEach { $0.cancel() }
        if let localEventMonitor {
            NSEvent.removeMonitor(localEventMonitor)
        }
        localEventMonitor = nil
    }
}
