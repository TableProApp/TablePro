import AppKit
import Combine
import QuartzCore
import TableProFFI

// The terminal grid: one layer per viewport row drawn from the core's frame, a cursor and an input method's text above
// them. It reads frames through its own reader, which a tab switch frees; the session keeps running without it.
@MainActor
final class TerminalSurfaceView: NSView {
    let session: TerminalTabSession
    var reader: TerminalFrameReader?
    let renderer: TerminalGlyphRenderer
    var metrics: TerminalMetrics
    var palette: TerminalPalette
    var onScrollbar: ((TerminalScrollbar) -> Void)?
    var onFind: (() -> Void)?
    var onRender: (() -> Void)?

    private var rowLayers: [TerminalRowLayer] = []
    let cursorLayer = CALayer()
    let preeditLayer = CATextLayer()
    private lazy var clock = TerminalFrameClock(view: self) { [weak self] in
        self?.render()
    }
    private var readerRevision = -1
    private var fullRedraw = true
    private var themeChanges: AnyCancellable?
    private var fontChanges: AnyCancellable?
    private var preferenceChanges: AnyCancellable?

    // The newest fetch, which link and accessibility reads use until the next one.
    private(set) var lastFrame: TerminalFrame?
    // The reader fetched a frame, so its text model has one to read even after a fetch that failed.
    private(set) var hasFrame = false
    private(set) var lastScrollbar: TerminalScrollbar?
    private var windowChanges: [AnyCancellable] = []
    private(set) var cols = 0
    private(set) var rows = 0
    private(set) var cursor: TerminalCursor?
    private(set) var generation: UInt64 = 0
    private(set) var isAlternateScreen = false

    var markedText = NSMutableAttributedString()
    var markedSelection = NSRange(location: 0, length: 0)
    // A selection changed, which accessibility hears once the frame that shows it is fetched.
    var selectionChangePending = false
    var keyTextAccumulator: [String]?
    // Where the pointer last was in a selection drag, whose first cell the core keeps on its content.
    var selectionDragLocation: CGPoint?
    // Scrolls while a selection drag is past the top or bottom row.
    var dragAutoscroll: Timer?
    var linkTracking: NSTrackingArea?
    var hoveredLink: UInt32 = 0
    var accessibilityChangePending = false
    private var focusReported: Bool?
    // A trackpad's fractions of a row, until they add up to one.
    var scrollRemainder: CGFloat = 0
    // The buttons whose press went to the program, so their drag and release follow it there.
    var forwardedButtons: Set<Int> = []

    init(session: TerminalTabSession) {
        self.session = session
        metrics = TerminalMetrics(font: TerminalPreferences.font, scale: NSScreen.main?.backingScaleFactor ?? 2)
        palette = TerminalPalette.current(for: NSApp.effectiveAppearance)
        renderer = TerminalGlyphRenderer(metrics: metrics, palette: palette)
        super.init(frame: .zero)
        wantsLayer = true
        layerContentsRedrawPolicy = .never
        setAccessibilityIdentifier("terminal.surface")
        configureOverlays()
        themeChanges = ThemeScope.live.changes.sink { [weak self] _ in
            MainActor.assumeIsolated { self?.appearanceChanged() }
        }
        fontChanges = ThemeEngine.shared.$editorFonts.dropFirst().sink { [weak self] _ in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.metricsChanged() }
            }
        }
        preferenceChanges = NotificationCenter.default.publisher(for: .terminalPreferencesDidChange)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.session.core.setOptionAsAlt(optionAsAlt: TerminalPreferences.optionAsAlt())
                }
            }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override var acceptsFirstResponder: Bool { true }
    override nonisolated var isFlipped: Bool { false }
    override var wantsUpdateLayer: Bool { true }
    override func updateLayer() {}

    override func makeBackingLayer() -> CALayer {
        let layer = CALayer()
        layer.backgroundColor = palette.background.cgColor
        return layer
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        windowChanges.removeAll()
        guard let window else {
            reportFocus(false)
            clock.stop()
            endSelectionDrag()
            return
        }
        // A switch to another window keeps this one's first responder, so focus reports follow the key window too.
        let center = NotificationCenter.default
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            windowChanges.append(center.publisher(for: name, object: window).sink { [weak self] _ in
                MainActor.assumeIsolated { self?.keyWindowChanged() }
            })
        }
        metricsChanged()
        appearanceChanged()
        // A setting changed while the tab showed no view had no one to hear it, so the program gets both again.
        try? session.core.setTheme(theme: palette.theme)
        session.core.setOptionAsAlt(optionAsAlt: TerminalPreferences.optionAsAlt())
        requestFrame()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        metricsChanged()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        appearanceChanged()
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        resizeProgram()
        fullRedraw = true
        requestFrame()
    }

    override func becomeFirstResponder() -> Bool {
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated { self?.keyWindowChanged() }
        }
        return true
    }

    // Losing focus is reported at once: a tab switch removes this view before a later turn could tell the program.
    override func resignFirstResponder() -> Bool {
        reportFocus(false)
        updateCursorAppearance()
        return true
    }

    private func reportFocus(_ focused: Bool) {
        guard focusReported != focused else { return }
        focusReported = focused
        _ = session.core.focus(gained: focused)
    }

    // The program hears focus once per change of the window's key state and this view's first responder together.
    private func keyWindowChanged() {
        reportFocus(isFirstResponderInKeyWindow)
        if let cursor {
            placeCursor(cursor)
        }
        updateCursorAppearance()
    }

    // MARK: Frames

    func requestFrame() {
        clock.requestFrame()
    }

    // A Reopen gave the tab a new program, so the old reader's frames are gone with it.
    private func ensureReader() -> TerminalFrameReader? {
        if readerRevision != session.revision {
            lastFrame = nil
            hasFrame = false
            reader = nil
            reader = TerminalFrameReader(session.core)
            readerRevision = session.revision
            fullRedraw = true
            resizeProgram()
        }
        return reader
    }

    func render() {
        guard window != nil, let reader = ensureReader() else { return }
        // A fetch ends the last frame whether or not it returns a new one, so nothing reads the old one after.
        lastFrame = nil
        guard let frame = reader.fetch() else {
            requestFrame()
            return
        }
        let resized = frame.cols != cols || frame.rows != rows
        let redrawAll = fullRedraw || frame.isFullRedraw || resized
        cols = frame.cols
        rows = frame.rows
        isAlternateScreen = frame.isAlternateScreen
        layer?.backgroundColor = renderer.color(frame.background)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        placeRows(count: frame.rows)
        for y in 0..<frame.rows {
            let row = frame.row(y)
            let rowLayer = rowLayers[y]
            guard redrawAll || row.isDirty || rowLayer.shaped == nil else { continue }
            let signature = renderer.signature(of: frame, row: y)
            if rowLayer.shaped?.signature == signature, !redrawAll {
                continue
            }
            rowLayer.shaped = renderer.shape(frame, row: y, signature: signature)
            rowLayer.metrics = metrics
            rowLayer.setNeedsDisplay()
        }
        let changed = frame.generation != generation
        generation = frame.generation
        lastFrame = frame
        hasFrame = true
        cursor = frame.cursor
        placeCursor(frame.cursor)
        placePreedit()
        CATransaction.commit()
        fullRedraw = false
        lastScrollbar = frame.scrollbar
        onScrollbar?(frame.scrollbar)
        onRender?()
        if changed {
            scheduleAccessibilityChange()
        }
        if selectionChangePending {
            selectionChangePending = false
            NSAccessibility.post(element: self, notification: .selectedTextChanged)
        }
    }

    private func placeRows(count: Int) {
        let scale = window?.backingScaleFactor ?? metrics.scale
        while rowLayers.count < count {
            let rowLayer = TerminalRowLayer()
            rowLayer.contentsScale = scale
            layer?.addSublayer(rowLayer)
            rowLayers.append(rowLayer)
        }
        while rowLayers.count > count {
            rowLayers.removeLast().removeFromSuperlayer()
        }
        for (y, rowLayer) in rowLayers.enumerated() {
            let frame = cellRect(x: 0, y: y, width: max(cols, 1))
            if rowLayer.frame != frame {
                rowLayer.frame = frame
                rowLayer.setNeedsDisplay()
            }
        }
    }

    private func placeCursor(_ cursor: TerminalCursor) {
        let shown = cursor.isVisible && cursor.isInViewport && markedText.length == 0
        cursorLayer.isHidden = !shown
        guard shown else { return }
        var rect = cellRect(x: cursor.x, y: cursor.y, width: 1)
        switch cursor.style {
        case .bar:
            rect.size.width = max(1 / metrics.scale * 2, metrics.cellWidth * 0.12)
        case .underline:
            rect.size.height = max(metrics.lineThickness * 2, 2 / metrics.scale)
        case .block, .hollowBlock:
            break
        }
        cursorLayer.frame = rect
        let color = cursor.color & 0xFF == 0 ? palette.foreground.cgColor : renderer.color(cursor.color)
        let hollow = cursor.style == .hollowBlock || !isFirstResponderInKeyWindow
        cursorLayer.backgroundColor = hollow && cursor.style == .block || cursor.style == .hollowBlock
            ? nil : color.copy(alpha: 0.7)
        cursorLayer.borderColor = color
        cursorLayer.borderWidth = hollow ? metrics.lineThickness : 0
        updateCursorAppearance()
    }

    var isFirstResponderInKeyWindow: Bool {
        window?.isKeyWindow == true && window?.firstResponder === self
    }

    func updateCursorAppearance() {
        let blinks = cursor?.isBlinking == true && isFirstResponderInKeyWindow
            && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        if blinks, cursorLayer.animation(forKey: "blink") == nil {
            let blink = CABasicAnimation(keyPath: "opacity")
            blink.fromValue = 1
            blink.toValue = 0
            blink.duration = 0.6
            blink.autoreverses = true
            blink.repeatCount = .infinity
            cursorLayer.add(blink, forKey: "blink")
        } else if !blinks {
            cursorLayer.removeAnimation(forKey: "blink")
        }
    }

    // In the view's coordinates, row 0 at the top.
    func cellRect(x: Int, y: Int, width: Int) -> CGRect {
        CGRect(
            x: TerminalMetrics.padding + CGFloat(x) * metrics.cellWidth,
            y: bounds.height - TerminalMetrics.padding - CGFloat(y + 1) * metrics.cellHeight,
            width: CGFloat(width) * metrics.cellWidth,
            height: metrics.cellHeight
        )
    }

    // The cell under a point in the view's coordinates, clamped to the grid.
    func cell(at point: CGPoint) -> (x: Int, y: Int) {
        let x = Int(((point.x - TerminalMetrics.padding) / metrics.cellWidth).rounded(.down))
        let y = Int(((bounds.height - TerminalMetrics.padding - point.y) / metrics.cellHeight).rounded(.down))
        return (min(max(x, 0), max(cols - 1, 0)), min(max(y, 0), max(rows - 1, 0)))
    }

    var surfaceSize: TerminalSurface {
        let scale = metrics.scale
        let padding = UInt32((TerminalMetrics.padding * scale).rounded())
        return TerminalSurface(
            widthPx: UInt32(max(bounds.width * scale, 0)),
            heightPx: UInt32(max(bounds.height * scale, 0)),
            cellWidthPx: metrics.cellWidthPixels,
            cellHeightPx: metrics.cellHeightPixels,
            paddingTopPx: padding,
            paddingBottomPx: padding,
            paddingLeftPx: padding,
            paddingRightPx: padding
        )
    }

    private func resizeProgram() {
        guard bounds.width > 0, bounds.height > 0 else { return }
        let columns = Int((bounds.width - TerminalMetrics.padding * 2) / metrics.cellWidth)
        let lines = Int((bounds.height - TerminalMetrics.padding * 2) / metrics.cellHeight)
        let size = TerminalSize(
            cols: UInt16(clamping: max(2, columns)),
            rows: UInt16(clamping: max(2, lines)),
            cellWidthPx: metrics.cellWidthPixels,
            cellHeightPx: metrics.cellHeightPixels
        )
        try? session.core.resize(size: size)
    }

    private func metricsChanged() {
        let scale = window?.backingScaleFactor ?? metrics.scale
        let updated = TerminalMetrics(font: TerminalPreferences.font, scale: scale)
        guard updated != metrics || rowLayers.first?.contentsScale != scale else { return }
        metrics = updated
        renderer.update(metrics: metrics, palette: palette)
        for rowLayer in rowLayers {
            rowLayer.contentsScale = scale
        }
        preeditLayer.contentsScale = scale
        preeditLayer.font = metrics.regular
        preeditLayer.fontSize = CTFontGetSize(metrics.regular)
        resizeProgram()
        fullRedraw = true
        requestFrame()
    }

    private func appearanceChanged() {
        let updated = TerminalPalette.current(for: effectiveAppearance)
        guard updated != palette else { return }
        palette = updated
        renderer.update(metrics: metrics, palette: palette)
        try? session.core.setTheme(theme: palette.theme)
        preeditLayer.foregroundColor = palette.foreground.cgColor
        preeditLayer.backgroundColor = palette.background.cgColor
        fullRedraw = true
        requestFrame()
    }

    private func configureOverlays() {
        for overlay in [cursorLayer, preeditLayer] {
            overlay.anchorPoint = .zero
            overlay.actions = ["position": NSNull(), "bounds": NSNull(), "hidden": NSNull(), "frame": NSNull(), "contents": NSNull()]
            overlay.isHidden = true
        }
        cursorLayer.zPosition = 10
        preeditLayer.zPosition = 20
        preeditLayer.isWrapped = false
        preeditLayer.truncationMode = .none
        layer?.addSublayer(cursorLayer)
        layer?.addSublayer(preeditLayer)
    }

    func placePreedit() {
        guard markedText.length > 0, let cursor else {
            preeditLayer.isHidden = true
            return
        }
        let attributes: [NSAttributedString.Key: Any] = [
            .font: metrics.regular,
            .foregroundColor: palette.foreground,
            .underlineStyle: NSUnderlineStyle.single.rawValue,
        ]
        let text = NSAttributedString(string: markedText.string, attributes: attributes)
        preeditLayer.string = text
        let width = max(metrics.cellWidth, ceil(text.size().width))
        var rect = cellRect(x: cursor.x, y: cursor.y, width: 1)
        rect.size.width = width
        preeditLayer.frame = rect
        preeditLayer.backgroundColor = palette.background.cgColor
        preeditLayer.isHidden = false
        cursorLayer.isHidden = true
    }

    // Typing into history the user scrolled to would run a command they cannot see, so input brings the prompt back.
    func returnToPrompt() {
        guard let scrollbar = lastScrollbar, scrollbar.offset + scrollbar.length < scrollbar.total else { return }
        try? session.core.scroll(target: .bottom)
        requestFrame()
    }

    // The tab went away or the program was replaced: frames from the old reader must not be read again.
    func releaseReader() {
        endSelectionDrag()
        lastFrame = nil
        hasFrame = false
        reader = nil
        readerRevision = -1
        clock.stop()
    }
}
