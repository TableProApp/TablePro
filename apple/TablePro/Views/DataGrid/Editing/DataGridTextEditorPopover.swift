//
//  DataGridTextEditorPopover.swift
//  TablePro
//

import AppKit
import TableProTheme

// The field editor cannot grow past its row, so a multi-line or long value edits here; read-only, it is the viewer.
@MainActor
final class DataGridTextEditorPopover: NSObject, NSPopoverDelegate, NSTextViewDelegate {
    enum Ending: Equatable {
        case commit(CellEditorMovement?)
        case cancel
    }

    // An edit lays a wrapped paragraph out again whole: the first key took 15 s and 2 GB at 1 MiB, 0.4 s at 256 KB (#4442).
    static let wrapLimit = 262_144
    // Select-all draws a selection over every visual line: 2.3 s of main on a wrapped 1 MiB value, 49 ms for a caret (#4442).
    static let selectAllLimit = 65_536

    private static let minimumWidth: CGFloat = 320
    private static let maximumWidth: CGFloat = 560
    private static let minimumHeight: CGFloat = 80
    private static let maximumHeight: CGFloat = 360

    let popover = NSPopover()
    let textView: DataGridPopoverTextView
    let isEditable: Bool
    // Fixed at open: a value with a line break takes Return as a new line and commits on Command-Return.
    let takesReturnAsLine: Bool
    var onEnd: ((Ending, String) -> Void)?
    // The text window a drag turns this into; the window takes the text, so the cell's edit ends without it.
    var onDetach: ((String) -> NSWindow?)?

    private var hasEnded = false
    private var detachedWindow: NSWindow?
    // Held, or their subscriptions stop at the first change.
    private var style: ThemeTextViewStyle?
    private var invisibleCharacters: InvisibleCharacterTextDisplay?

    init(text: String, isEditable: Bool, cellWidth: CGFloat, scope: ThemeScope) {
        self.isEditable = isEditable
        takesReturnAsLine = isEditable && text.containsLineBreak
        let font = ThemeEngine.shared.dataGridFonts.regular
        let size = Self.contentSize(for: text, cellWidth: cellWidth, font: font)
        let scrollView = NSScrollView(frame: NSRect(origin: .zero, size: size))
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder
        scrollView.drawsBackground = true
        scrollView.backgroundColor = scope.palette.color(.editorBackground, otherwise: .textBackgroundColor)
        scrollView.autoresizingMask = [.width, .height]

        let textView = DataGridPopoverTextView(usingTextLayoutManager: true)
        textView.frame = NSRect(origin: .zero, size: scrollView.contentSize)
        textView.isEditable = isEditable
        textView.isSelectable = true
        textView.isRichText = false
        textView.allowsUndo = true
        textView.importsGraphics = false
        TextValueEditor.disableSubstitutions(in: textView)
        textView.font = font
        textView.textColor = .textColor
        textView.backgroundColor = .textBackgroundColor
        textView.textContainerInset = NSSize(width: 4, height: 6)
        Self.applyLayout(to: textView, for: text, width: scrollView.contentSize.width)
        scrollView.hasHorizontalScroller = !Self.wraps(text)
        self.textView = textView
        super.init()

        textView.editorPopover = self
        style = ThemeTextViewStyle(textView: textView, scope: scope)
        invisibleCharacters = InvisibleCharacterTextDisplay.install(
            on: textView,
            isEnabled: AppSettingsManager.shared.dataGrid.showInvisibleCharacters
        )
        textView.string = text
        textView.delegate = self
        textView.setAccessibilityIdentifier(isEditable ? "grid-text-editor" : "grid-text-viewer")
        scrollView.documentView = textView

        let controller = NSViewController()
        controller.view = scrollView
        popover.contentViewController = controller
        popover.contentSize = size
        popover.behavior = .transient
        popover.animates = false
        popover.delegate = self
    }

    static func wraps(_ text: String) -> Bool {
        (text as NSString).length <= wrapLimit
    }

    // maxSize stays unbounded, or a long line is clipped at the popover's edge instead of scrolling.
    static func applyLayout(to textView: NSTextView, for text: String, width: CGFloat) {
        let unbounded = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.minSize = .zero
        textView.maxSize = unbounded
        textView.isVerticallyResizable = true
        let wrapping = wraps(text)
        textView.isHorizontallyResizable = !wrapping
        textView.autoresizingMask = wrapping ? [.width] : []
        textView.textContainer?.widthTracksTextView = wrapping
        textView.textContainer?.containerSize = wrapping
            ? NSSize(width: width, height: CGFloat.greatestFiniteMagnitude)
            : unbounded
    }

    static func contentSize(for text: String, cellWidth: CGFloat, font: NSFont) -> NSSize {
        let width = min(max(cellWidth, minimumWidth), maximumWidth)
        let lineHeight = (font.ascender - font.descender + font.leading).rounded(.up)
        var lines = 1
        let scalars = text.unicodeScalars
        var previous: Unicode.Scalar?
        for scalar in scalars where lines < 40 {
            if scalar == "\r" || (scalar == "\n" && previous != "\r") {
                lines += 1
            }
            previous = scalar
        }
        let characterWidth = max(1, ("0" as NSString).size(withAttributes: [.font: font]).width)
        let charactersPerLine = max(1, Int((width - 16) / characterWidth))
        let wrappedLines = wraps(text) ? (text.utf16.count / charactersPerLine) : 0
        let height = CGFloat(lines + wrappedLines) * lineHeight + 16
        return NSSize(width: width, height: min(max(height, minimumHeight), maximumHeight))
    }

    func show(relativeTo rect: NSRect, of view: NSView, selection: NSRange?) {
        // A window off screen has no place on screen to point the popover at.
        if view.window?.isVisible == true {
            popover.show(relativeTo: rect, of: view, preferredEdge: .maxY)
            textView.window?.makeFirstResponder(textView)
        }
        let length = (textView.string as NSString).length
        if let selection {
            let location = min(max(selection.location, 0), length)
            textView.setSelectedRange(NSRange(location: location, length: min(max(selection.length, 0), length - location)))
        } else if isEditable, length <= Self.selectAllLimit {
            textView.selectAll(nil)
        } else {
            // Setting `string` leaves the caret at the end, which opened a long value scrolled to its last line.
            textView.setSelectedRange(NSRange(location: 0, length: 0))
        }
        textView.scrollRangeToVisible(textView.selectedRange())
    }

    var isShown: Bool { popover.isShown && !hasEnded }

    func end(_ ending: Ending) {
        guard !hasEnded else { return }
        hasEnded = true
        let text = textView.string
        style?.detach()
        style = nil
        invisibleCharacters = nil
        popover.close()
        onEnd?(ending, text)
        onEnd = nil
    }

    // A click outside or an app switch closes it; what was typed is kept, as when focus leaves a field.
    func popoverDidClose(_ notification: Notification) {
        if let window = detachedWindow {
            detachedWindow = nil
            end(.cancel)
            if !window.isVisible {
                window.makeKeyAndOrderFront(nil)
            }
            SecondaryWindowShell.focusFirstTextInput(in: window)
            return
        }
        end(isEditable ? .commit(nil) : .cancel)
    }

    func popoverShouldDetach(_ popover: NSPopover) -> Bool {
        onDetach != nil && !hasEnded
    }

    func detachableWindow(for popover: NSPopover) -> NSWindow? {
        guard let onDetach, !hasEnded, let window = onDetach(textView.string) else { return nil }
        detachedWindow = window
        return window
    }

    func textView(_ textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        switch commandSelector {
        case #selector(NSResponder.insertNewline(_:)):
            guard !takesReturnAsLine else { return false }
            end(isEditable ? .commit(nil) : .cancel)
            return true
        case #selector(NSResponder.cancelOperation(_:)):
            end(.cancel)
            return true
        case #selector(NSResponder.insertTab(_:)):
            return leave(.tab, from: textView)
        case #selector(NSResponder.insertBacktab(_:)):
            return leave(.backtab, from: textView)
        case #selector(NSResponder.moveUp(_:)):
            return leaveVertically(.up, from: textView)
        case #selector(NSResponder.moveDown(_:)):
            return leaveVertically(.down, from: textView)
        default:
            return false
        }
    }

    // An arrow during an IME composition moves through the composition.
    private func leaveVertically(_ movement: CellEditorMovement, from textView: NSTextView) -> Bool {
        guard isEditable, !textView.hasMarkedText() else { return false }
        let exit = CellEditorArrowExit(
            text: textView.string as NSString,
            selection: textView.selectedRange(),
            isUpstream: Self.caretIsUpstream(in: textView)
        ) { location, isUpstream in
            Self.linePlacement(of: location, isUpstream: isUpstream, in: textView)
        }
        guard movement == .up ? exit.canExitUp : exit.canExitDown else { return false }
        end(.commit(movement))
        return true
    }

    private static func caretIsUpstream(in textView: NSTextView) -> Bool {
        guard let selection = textView.textLayoutManager?.textSelections.first else {
            return textView.selectionAffinity == .upstream
        }
        return selection.affinity == .upstream
    }

    // TextKit 2 only: reading `layoutManager` would turn the view to TextKit 1 for good.
    static func linePlacement(
        of location: Int,
        isUpstream: Bool,
        in textView: NSTextView
    ) -> CellEditorArrowExit.LinePlacement {
        guard textView.textContainer?.widthTracksTextView == true,
              let layoutManager = textView.textLayoutManager
        else { return .only }
        let documentStart = layoutManager.documentRange.location
        let length = layoutManager.offset(from: documentStart, to: layoutManager.documentRange.endLocation)
        guard length > 0 else { return .only }
        // The end of the text has no fragment of its own, so it is read from the character before it.
        guard let lookup = layoutManager.location(documentStart, offsetBy: min(max(location, 0), length - 1)),
              var fragment = layoutManager.textLayoutFragment(for: lookup)
        else { return .only }
        if fragment.state != .layoutAvailable {
            layoutManager.ensureLayout(for: fragment.rangeInElement)
            guard let laidOut = layoutManager.textLayoutFragment(for: lookup) else { return .only }
            fragment = laidOut
        }
        let lines = fragment.textLineFragments
        guard lines.count > 1, let first = lines.first, let last = lines.last else { return .only }
        let local = location - layoutManager.offset(from: documentStart, to: fragment.rangeInElement.location)
        let firstEnd = NSMaxRange(first.characterRange)
        let lastStart = last.characterRange.location
        // At a soft break one offset is both the end of a line and the start of the next; the affinity says which.
        let isFirst = location <= 0 || local < firstEnd || (isUpstream && local == firstEnd)
        let isLast = location >= length || local > lastStart || (local == lastStart && !isUpstream)
        return CellEditorArrowExit.LinePlacement(isFirst: isFirst, isLast: isLast)
    }

    // A literal tab is not what Tab was pressed for, so a composition swallows it.
    private func leave(_ movement: CellEditorMovement, from textView: NSTextView) -> Bool {
        guard !textView.hasMarkedText() else { return true }
        end(isEditable ? .commit(movement) : .cancel)
        return true
    }
}

// Typing undo stays here, apart from the window's history of committed edits.
@MainActor
final class DataGridPopoverTextView: NSTextView {
    private let storedUndoManager = UndoManager()

    weak var editorPopover: DataGridTextEditorPopover?

    override var undoManager: UndoManager? { storedUndoManager }

    // Cmd+S saves what is typed: commit first, then let Save run. Cmd+Return commits, ahead of the menu's Run.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let modifiers = event.modifierFlags.intersection([.command, .shift, .option, .control])
        guard modifiers == .command, let editorPopover, editorPopover.isEditable else {
            return super.performKeyEquivalent(with: event)
        }
        switch event.charactersIgnoringModifiers {
        case "s":
            editorPopover.end(.commit(nil))
            return false
        case "\r", "\u{3}":
            guard !hasMarkedText() else { return super.performKeyEquivalent(with: event) }
            editorPopover.end(.commit(nil))
            return true
        default:
            return super.performKeyEquivalent(with: event)
        }
    }
}
