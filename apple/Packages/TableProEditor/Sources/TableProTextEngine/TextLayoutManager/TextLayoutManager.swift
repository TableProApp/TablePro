//
//  TextLayoutManager.swift
//  TableProTextEngine
//
//  Created by Khan Winter on 6/21/23.
//

import AppKit
import Foundation

/// The text layout manager manages laying out lines in a code document.
public class TextLayoutManager: NSObject {
    // MARK: - Public Properties

    public weak var delegate: TextLayoutManagerDelegate?
    public var lineHeightMultiplier: CGFloat {
        didSet {
            setNeedsLayout()
        }
    }
    public var wrapLines: Bool {
        didSet {
            guard wrapLines != oldValue else { return }
            invalidateLineWidths()
        }
    }
    public var specialCharacterStyle: SpecialCharacterStyle? {
        didSet {
            guard specialCharacterStyle != oldValue else { return }
            invalidateLineWidths()
            layoutView?.needsDisplay = true
        }
    }
    public var detectedLineEnding: LineEnding = .lineFeed
    /// The edge insets to inset all text layout with.
    public var edgeInsets: HorizontalEdgeInsets = .zero {
        didSet {
            delegate?.layoutManagerMaxWidthDidChange(newWidth: maxLineWidth + edgeInsets.horizontal)
            setNeedsLayout()
        }
    }

    /// The number of lines in the document
    public var lineCount: Int {
        lineStorage.count
    }

    /// The strategy to use when breaking lines. Defaults to ``LineBreakStrategy/word``.
    public var lineBreakStrategy: LineBreakStrategy = .word {
        didSet {
            setNeedsLayout()
        }
    }

    /// The amount of extra vertical padding used to lay out lines in before they come into view.
    ///
    /// This solves a small problem with layout performance, if you're seeing layout lagging behind while scrolling,
    /// adjusting this value higher may help fix that.
    /// Defaults to `350`.
    public var verticalLayoutPadding: CGFloat = 350 {
        didSet {
            setNeedsLayout()
        }
    }

    public weak var renderDelegate: TextLayoutManagerRenderDelegate? {
        didSet {
            // Rebuild using potentially overridden behavior.
            cachedLineHeightEstimate = nil
            lineStorage.removeAll()
            prepareTextLines()
        }
    }

    public let attachments = TextAttachmentManager()

    /// When `false`, this layout manager ignores text storage edits. Used to suspend a secondary layout manager that
    /// is not currently visible (such as a hidden minimap) so it does not rebuild its line storage on every edit.
    public var processesEdits: Bool = true

    public weak var invisibleCharacterDelegate: InvisibleCharactersDelegate? {
        didSet {
            lineFragmentRenderer.invisibleCharacterDelegate = invisibleCharacterDelegate
            layoutView?.needsDisplay = true
        }
    }

    // MARK: - Internal

    weak var textStorage: NSTextStorage?
    public var lineStorage: TextLineStorage<TextLine> = TextLineStorage()
    var markedTextManager = MarkedTextManager()
    let viewReuseQueue: ViewReuseQueue<LineFragmentView, LineFragment.ID> = ViewReuseQueue()
    let lineFragmentRenderer: LineFragmentRenderer

    package var visibleLineIds: Set<TextLine.ID> = []
    /// Used to force a complete re-layout using `setNeedsLayout`
    package var needsLayout: Bool = false

    // Set by every request for layout, and cleared by the pass that answers it.
    package var layoutWasRequested = false

    /// The document span whose geometry has changed since a layout pass last reported one.
    ///
    /// Accumulated rather than reported as it happens, because geometry cannot be read until the lines it belongs to
    /// have been laid out again, and because a change made while no pass is running would otherwise be lost.
    var pendingGeometryInvalidation: NSRange?

    package var transactionCounter: Int = 0
    public var isInTransaction: Bool {
        transactionCounter > 0
    }

    /// Guard variable for an assertion check in debug builds.
    /// Ensures that layout calls are not overlapping, potentially causing layout issues.
    var layoutLock = NSLock()

    weak var layoutView: NSView?

    /// The width of the widest line laid out so far.
    ///
    /// Published from ``TextLineStorage/maxWidth`` when a layout pass finishes, so it falls when the widest line is
    /// deleted or narrowed as well as rising when a wider one is laid out.
    /// - Note: A line that has never been laid out counts as zero wide, so this is not *the* maximum width of the
    ///         document until every line has been laid out.
    var maxLineWidth: CGFloat = 0 {
        didSet {
            delegate?.layoutManagerMaxWidthDidChange(newWidth: maxLineWidth + edgeInsets.horizontal)
        }
    }

    /// The maximum width available to lay out lines in, used to determine how much space is available for laying out
    /// lines. Evals to `.greatestFiniteMagnitude` when ``wrapLines`` is `false`.
    public var maxLineLayoutWidth: CGFloat {
        wrapLines ? wrapLinesWidth : .greatestFiniteMagnitude
    }

    /// The width of the space available to draw text fragments when wrapping lines.
    public var wrapLinesWidth: CGFloat {
        (delegate?.textViewportSize().width ?? .greatestFiniteMagnitude) - edgeInsets.horizontal
    }

    // MARK: - Init

    /// Initialize a text layout manager and prepare it for use.
    /// - Parameters:
    ///   - textStorage: The text storage object to use as a data source.
    ///   - lineHeightMultiplier: The multiplier to use for line heights.
    ///   - wrapLines: Set to true to wrap lines to the visible editor width.
    ///   - textView: The view to layout text fragments in.
    ///   - delegate: A delegate for the layout manager.
    public init(
        textStorage: NSTextStorage,
        lineHeightMultiplier: CGFloat,
        wrapLines: Bool,
        textView: NSView,
        delegate: TextLayoutManagerDelegate?,
        renderDelegate: TextLayoutManagerRenderDelegate? = nil,
        invisibleCharacterDelegate: InvisibleCharactersDelegate? = nil
    ) {
        self.textStorage = textStorage
        self.lineHeightMultiplier = lineHeightMultiplier
        self.wrapLines = wrapLines
        self.layoutView = textView
        self.delegate = delegate
        self.renderDelegate = renderDelegate
        self.lineFragmentRenderer = LineFragmentRenderer(
            textStorage: textStorage,
            invisibleCharacterDelegate: invisibleCharacterDelegate
        )
        self.invisibleCharacterDelegate = invisibleCharacterDelegate
        super.init()
        prepareTextLines()
        attachments.layoutManager = self
    }

    /// Prepares the layout manager for use.
    /// Parses the text storage object into lines and builds the `lineStorage` object from those lines.
    func prepareTextLines() {
        guard lineStorage.isEmpty, let textStorage else { return }
        #if DEBUG
        // Grab some performance information if debugging.
        var info = mach_timebase_info()
        guard mach_timebase_info(&info) == KERN_SUCCESS else { return }
        let start = mach_absolute_time()
        #endif

        lineStorage.buildFromTextStorage(textStorage, estimatedLineHeight: estimateLineHeight())
        detectedLineEnding = LineEnding.detectLineEnding(lineStorage: lineStorage, textStorage: textStorage)

        #if DEBUG
        let end = mach_absolute_time()
        let elapsed = end - start
        let nanos = elapsed * UInt64(info.numer) / UInt64(info.denom)
        let sec = TimeInterval(nanos) / TimeInterval(NSEC_PER_SEC)
        // This used to be logged every time. However we're now confident enough in the performance of this method
        // that it's not useful to log it anymore unless it's an odd number. Taking ~500ms for a >500k loc file
        // is normal. More than 1s for any document is not normal.
        if sec >= 1 {
            logger.warning("TextLayoutManager built in: \(sec, privacy: .public)s")
        }
        #endif
    }

    /// The lines a document was laid out in, kept while the editor shows another document.
    public struct DetachedLines {
        let lines: TextLineStorage<TextLine>
        let lineEnding: LineEnding

        /// The number of lines.
        public var count: Int { lines.count }
    }

    /// Hands over the line storage and leaves an empty one in its place, so the document can be shown again without
    /// being split into lines a second time.
    public func detachLines() -> DetachedLines {
        let detached = DetachedLines(lines: lineStorage, lineEnding: detectedLineEnding)
        lineStorage = TextLineStorage()
        return detached
    }

    /// Resets the layout manager to an initial state, rebuilding line storage from the current text storage.
    public func reset() {
        lineStorage.removeAll()
        resetLayoutState()
    }

    /// Resets like ``reset()``, but takes lines detached from the text storage it now shows instead of building them.
    public func reset(adopting detached: DetachedLines) {
        lineStorage.removeAll()
        lineStorage = detached.lines
        detectedLineEnding = detached.lineEnding
        // A line typeset before was typeset with the settings and fold attachments of that time, so it is typeset
        // again when it next comes into view. Splitting the text into lines is what is not repeated.
        for position in lineStorage {
            position.data.discardTypesetting()
        }
        resetLayoutState()
    }

    private func resetLayoutState() {
        visibleLineIds.removeAll()
        viewReuseQueue.usedViews.values.forEach { $0.removeFromSuperview() }
        viewReuseQueue.queuedViews.forEach { $0.removeFromSuperview() }
        viewReuseQueue.queuedViews.removeAll()
        viewReuseQueue.usedViews.removeAll()
        maxLineWidth = 0
        markedTextManager.removeAll()
        lineFragmentRenderer.textStorage = textStorage
        prepareTextLines()
        setNeedsLayout()
    }

    /// Estimates the line height for the current typing attributes.
    /// Takes into account ``TextLayoutManager/lineHeightMultiplier``.
    /// - Returns: The estimated line height.
    public func estimateLineHeight() -> CGFloat {
        if let cachedLineHeightEstimate {
            return cachedLineHeightEstimate
        } else if let estimate = renderDelegate?.estimatedLineHeight() {
            cachedLineHeightEstimate = estimate
            return estimate
        } else {
            let string = NSAttributedString(string: "0", attributes: delegate?.layoutManagerTypingAttributes() ?? [:])
            let typesetter = CTTypesetterCreateWithAttributedString(string)
            let ctLine = CTTypesetterCreateLine(typesetter, CFRangeMake(0, 1))
            var ascent: CGFloat = 0
            var descent: CGFloat = 0
            var leading: CGFloat = 0
            CTLineGetTypographicBounds(ctLine, &ascent, &descent, &leading)
            let height = (ascent + descent + leading) * lineHeightMultiplier
            cachedLineHeightEstimate = height
            return height
        }
    }

    /// The last known line height estimate. If  set to `nil`, will be recalculated the next time
    /// ``TextLayoutManager/estimateLineHeight()`` is called.
    private var cachedLineHeightEstimate: CGFloat?

    deinit {
        lineStorage.removeAll()
        layoutView = nil
        delegate = nil
    }
}
