//
//  ChatComposerField.swift
//  TablePro
//

import AppKit
import SwiftUI
import UniformTypeIdentifiers

// AppKit's own text field, so the bezel, focus ring and placeholder are the system's. Its editor is the composer's
// own: its typing history, image paste, Return to send and the @ list through AppKit's completion window.
struct ChatComposerField: NSViewRepresentable {
    @Binding var text: String
    let placeholder: String
    let maxLines: Int
    let acceptsImages: Bool
    let focusRequest: Int
    let mentionCandidates: (String) -> [MentionCandidate]
    let onSubmit: () -> Void
    let onCancel: () -> Void
    let onAttach: (ContextItem) -> Void
    let onPasteImageData: (Data, String) -> Void
    let onPasteImageFailed: (String) -> Void

    func makeNSView(context: Context) -> ChatComposerTextField {
        let field = ChatComposerTextField(maxLines: maxLines)
        field.delegate = context.coordinator
        field.placeholderString = placeholder
        field.stringValue = text
        context.coordinator.field = field
        context.coordinator.lastFocusRequest = focusRequest
        context.coordinator.refresh(from: self)
        return field
    }

    func updateNSView(_ field: ChatComposerTextField, context: Context) {
        context.coordinator.refresh(from: self)
        field.maxLines = maxLines
        if field.placeholderString != placeholder {
            field.placeholderString = placeholder
        }
        // Replacing the string under marked text cancels the input method's composition.
        if field.currentText != text, !field.composerEditor.hasMarkedText() {
            field.replaceText(with: text)
        }
        if context.coordinator.lastFocusRequest != focusRequest {
            context.coordinator.lastFocusRequest = focusRequest
            DispatchQueue.main.async { field.focusAtEnd() }
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(text: $text)
    }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        weak var field: ChatComposerTextField?
        var lastFocusRequest = 0
        private var text: Binding<String>
        private var onSubmit: () -> Void = {}
        private var onCancel: () -> Void = {}

        init(text: Binding<String>) {
            self.text = text
        }

        func refresh(from parent: ChatComposerField) {
            text = parent._text
            onSubmit = parent.onSubmit
            onCancel = parent.onCancel
            guard let editor = field?.composerEditor else { return }
            editor.mentionCandidates = parent.mentionCandidates
            editor.onAttachMention = parent.onAttach
            editor.acceptsImagePaste = parent.acceptsImages
            editor.onPasteImageData = parent.onPasteImageData
            editor.onPasteImageFailed = parent.onPasteImageFailed
        }

        func controlTextDidChange(_ notification: Notification) {
            guard let field else { return }
            text.wrappedValue = field.currentText
            field.invalidateIntrinsicContentSize()
            field.composerEditor.offerMentionsIfTyping()
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
            Self.handle(commandSelector, in: textView, modifiers: NSApp.currentEvent?.modifierFlags ?? [], submit: onSubmit, cancel: onCancel)
        }

        // Return sends; Shift- or Option-Return adds a line. Escape stays out of AppKit's word completion.
        static func handle(
            _ selector: Selector,
            in textView: NSTextView,
            modifiers: NSEvent.ModifierFlags,
            submit: () -> Void,
            cancel: () -> Void = {}
        ) -> Bool {
            switch selector {
            case #selector(NSResponder.insertNewline(_:)):
                if modifiers.contains(.shift) || modifiers.contains(.option) {
                    textView.insertNewlineIgnoringFieldEditor(nil)
                } else {
                    submit()
                }
                return true
            case #selector(NSResponder.insertLineBreak(_:)):
                textView.insertNewlineIgnoringFieldEditor(nil)
                return true
            case #selector(NSResponder.insertTab(_:)):
                return (textView as? ChatComposerFieldEditor)?.attachFirstMention() ?? false
            // Escape is AppKit's completion key: over an @ it opens the list, elsewhere it stays out of word completion.
            case #selector(NSResponder.cancelOperation(_:)):
                guard (textView as? ChatComposerFieldEditor)?.currentMention == nil else { return false }
                cancel()
                return true
            default:
                return false
            }
        }
    }
}

final class ChatComposerTextField: NSTextField {
    let composerEditor = ChatComposerFieldEditor()

    var maxLines: Int {
        didSet {
            guard oldValue != maxLines else { return }
            invalidateIntrinsicContentSize()
        }
    }

    // AppKit makes the cell with a text field's own defaults (focus ring, bezel), which a cell set afterwards lacks.
    override class var cellClass: AnyClass? {
        get { ChatComposerTextFieldCell.self }
        set { super.cellClass = newValue }
    }

    init(maxLines: Int) {
        self.maxLines = maxLines
        super.init(frame: .zero)
        isEditable = true
        isSelectable = true
        isBezeled = true
        bezelStyle = .roundedBezel
        drawsBackground = true
        font = .systemFont(ofSize: NSFont.systemFontSize)
        usesSingleLineMode = false
        lineBreakMode = .byWordWrapping
        cell?.wraps = true
        cell?.isScrollable = false
        cell?.truncatesLastVisibleLine = false
        allowsEditingTextAttributes = false
        importsGraphics = false
        setContentHuggingPriority(.required, for: .vertical)
        setContentCompressionResistancePriority(.required, for: .vertical)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ChatComposerTextField does not support NSCoder init")
    }

    // While editing, the cell's string lags the editor's.
    var currentText: String {
        currentEditor() === composerEditor ? composerEditor.string : stringValue
    }

    func replaceText(with text: String) {
        if currentEditor() === composerEditor {
            composerEditor.replaceAll(with: text)
        } else {
            stringValue = text
        }
        invalidateIntrinsicContentSize()
    }

    func focusAtEnd() {
        guard let window else { return }
        if currentEditor() !== composerEditor {
            window.makeFirstResponder(self)
        }
        let end = (composerEditor.string as NSString).length
        composerEditor.setSelectedRange(NSRange(location: end, length: 0))
    }

    // Grows a line at a time with its text, from one line up to `maxLines`; the editor scrolls past that.
    override var intrinsicContentSize: NSSize {
        guard let cell = cell?.copy() as? NSTextFieldCell else { return super.intrinsicContentSize }
        let width = bounds.width > 0 ? bounds.width : 240
        let bounding = NSRect(x: 0, y: 0, width: width, height: .greatestFiniteMagnitude)
        cell.stringValue = "X"
        let oneLine = cell.cellSize(forBounds: bounding).height
        var measured = currentText
        // A trailing newline starts a line that has no glyph yet.
        if measured.hasSuffix("\n") { measured += "X" }
        cell.stringValue = measured.isEmpty ? "X" : measured
        let content = cell.cellSize(forBounds: bounding).height
        let font = self.font ?? .systemFont(ofSize: NSFont.systemFontSize)
        let lineHeight = NSLayoutManager().defaultLineHeight(for: font)
        let tallest = oneLine + lineHeight * CGFloat(max(maxLines - 1, 0))
        return NSSize(width: NSView.noIntrinsicMetric, height: min(max(content, oneLine), tallest).rounded(.up))
    }

    override func setFrameSize(_ newSize: NSSize) {
        let widthChanged = newSize.width != frame.width
        super.setFrameSize(newSize)
        if widthChanged { invalidateIntrinsicContentSize() }
    }

    override func textDidChange(_ notification: Notification) {
        super.textDidChange(notification)
        invalidateIntrinsicContentSize()
    }
}

// Holds no state: AppKit copies a cell bit for bit, so the field editor lives on the field.
final class ChatComposerTextFieldCell: NSTextFieldCell {
    override func fieldEditor(for controlView: NSView) -> NSTextView? {
        (controlView as? ChatComposerTextField)?.composerEditor ?? super.fieldEditor(for: controlView)
    }

    // A typing action recorded against text AppKit empties at the end of editing would raise on undo.
    override func endEditing(_ textObj: NSText) {
        (textObj as? ChatComposerFieldEditor)?.endUndoSession()
        super.endEditing(textObj)
    }
}

final class ChatComposerFieldEditor: NSTextView {
    var mentionCandidates: (String) -> [MentionCandidate] = { _ in [] }
    var onAttachMention: (ContextItem) -> Void = { _ in }
    var acceptsImagePaste = false
    var onPasteImageData: ((Data, String) -> Void)?
    var onPasteImageFailed: ((String) -> Void)?

    // The list AppKit is showing; empty when the completion is AppKit's own word completion.
    private var offeredMentions: [MentionCandidate] = []

    init() {
        let container = NSTextContainer(size: NSSize(width: 0, height: CGFloat.greatestFiniteMagnitude))
        let layout = NSLayoutManager()
        layout.addTextContainer(container)
        let storage = NSTextStorage()
        storage.addLayoutManager(layout)
        super.init(frame: .zero, textContainer: container)
        isFieldEditor = true
        isRichText = false
        allowsUndo = true
        importsGraphics = false
    }

    override init(frame frameRect: NSRect, textContainer container: NSTextContainer?) {
        super.init(frame: frameRect, textContainer: container)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ChatComposerFieldEditor does not support NSCoder init")
    }

    // Its own typing history: the window's is the connection's, and the window's Undo routes into tab histories.
    private let typingUndoManager = UndoManager()

    override var undoManager: UndoManager? {
        typingUndoManager
    }

    func endUndoSession() {
        typingUndoManager.removeAllActions()
    }

    @objc func undo(_ sender: Any?) {
        typingUndoManager.undo()
    }

    @objc func redo(_ sender: Any?) {
        typingUndoManager.redo()
    }

    override func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action {
        case #selector(undo(_:)):
            Self.setTitle(typingUndoManager.undoMenuItemTitle, on: menuItem)
            return typingUndoManager.canUndo
        case #selector(redo(_:)):
            Self.setTitle(typingUndoManager.redoMenuItemTitle, on: menuItem)
            return typingUndoManager.canRedo
        default:
            return super.validateMenuItem(menuItem)
        }
    }

    // A title write re-lays out an open menu and cancels its tracking.
    private static func setTitle(_ title: String, on menuItem: NSMenuItem) {
        guard menuItem.title != title else { return }
        menuItem.title = title
    }

    // Through shouldChangeText and didChangeText, so undo and the delegate see the edit.
    func replaceAll(with text: String) {
        let selected = selectedRange()
        let oldLength = (string as NSString).length
        let full = NSRange(location: 0, length: oldLength)
        if shouldChangeText(in: full, replacementString: text) {
            textStorage?.replaceCharacters(in: full, with: text)
            didChangeText()
        }
        let newLength = (string as NSString).length
        // A caret at the old end, an empty composer included, follows the text, so typing after a slash pick lands after "/name ".
        let caret = selected.location >= oldLength ? newLength : min(selected.location, newLength)
        setSelectedRange(NSRange(location: caret, length: 0))
    }

    // MARK: - Mentions

    var currentMention: MentionMatch? {
        let selection = selectedRange()
        guard selection.length == 0, !hasMarkedText() else { return nil }
        return MentionDetector.detect(in: string, caret: selection.location)
    }

    // After the edit settles, so the list opens on the text that is there. AppKit inserts a lone completion without
    // showing a list (measured, macOS 27), so one match opens nothing until the name is typed in full; Tab attaches it
    // and Escape opens the list.
    func offerMentionsIfTyping() {
        guard !isCompleting, let mention = currentMention,
              Self.opensListWhileTyping(query: mention.query, candidates: mentionCandidates(mention.query)) else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self, !self.isCompleting, self.currentMention == mention, self.window != nil else { return }
            self.complete(nil)
        }
    }

    static func opensListWhileTyping(query: String, candidates: [MentionCandidate]) -> Bool {
        guard candidates.count == 1 else { return candidates.count > 1 }
        return candidates[0].displayLabel.caseInsensitiveCompare(query) == .orderedSame
    }

    // AppKit runs the list in a loop of its own and edits the text from inside it; this keeps those edits from
    // starting a second list.
    private var isCompleting = false

    override func complete(_ sender: Any?) {
        isCompleting = true
        defer { isCompleting = false }
        super.complete(sender)
    }

    override var rangeForUserCompletion: NSRange {
        currentMention?.range ?? super.rangeForUserCompletion
    }

    override func completions(
        forPartialWordRange charRange: NSRange,
        indexOfSelectedItem index: UnsafeMutablePointer<Int>
    ) -> [String]? {
        guard let mention = currentMention, mention.range == charRange else {
            offeredMentions = []
            return super.completions(forPartialWordRange: charRange, indexOfSelectedItem: index)
        }
        offeredMentions = mentionCandidates(mention.query)
        index.pointee = 0
        return Self.completionTitles(for: offeredMentions)
    }

    // AppKit hands back only the chosen string, so a table and a saved query both named "orders" need titles that
    // tell them apart.
    static func completionTitles(for candidates: [MentionCandidate]) -> [String] {
        let counts = Dictionary(candidates.map { ($0.displayLabel, 1) }, uniquingKeysWith: +)
        var used: Set<String> = []
        return candidates.map { candidate in
            var title = candidate.displayLabel
            if counts[title, default: 0] > 1 {
                title = String(format: String(localized: "%1$@ (%2$@)"), title, candidate.item.kindName)
            }
            var unique = title
            var number = 2
            while !used.insert(unique).inserted {
                unique = "\(title) \(number)"
                number += 1
            }
            return unique
        }
    }

    // A pick takes the "@query" out of the text and attaches the item as a token; no partial name is typed in.
    override func insertCompletion(_ word: String, forPartialWordRange charRange: NSRange, movement: Int, isFinal flag: Bool) {
        guard !offeredMentions.isEmpty else {
            super.insertCompletion(word, forPartialWordRange: charRange, movement: movement, isFinal: flag)
            return
        }
        guard flag else { return }
        let offered = offeredMentions
        offeredMentions = []
        // A list AppKit closes because the window stopped being key picks nothing.
        guard window?.isKeyWindow == true || movement != NSTextMovement.other.rawValue,
              let item = Self.pickedMention(word, movement: movement, offered: offered) else { return }
        if shouldChangeText(in: charRange, replacementString: "") {
            textStorage?.replaceCharacters(in: charRange, with: "")
            didChangeText()
        }
        setSelectedRange(NSRange(location: charRange.location, length: 0))
        onAttachMention(item)
    }

    // Escape hands back the typed text, which matches no offered name; Return, Tab and a click pick one.
    static func pickedMention(_ word: String, movement: Int, offered: [MentionCandidate]) -> ContextItem? {
        guard movement != NSTextMovement.cancel.rawValue,
              let index = completionTitles(for: offered).firstIndex(of: word) else { return nil }
        return offered[index].item
    }

    // Tab completes the @ at the caret with its first match, as Tab did in the old list; no list shows for a lone match.
    func attachFirstMention() -> Bool {
        guard let mention = currentMention, let first = mentionCandidates(mention.query).first else { return false }
        if shouldChangeText(in: mention.range, replacementString: "") {
            textStorage?.replaceCharacters(in: mention.range, with: "")
            didChangeText()
        }
        setSelectedRange(NSRange(location: mention.range.location, length: 0))
        onAttachMention(first.item)
        return true
    }

    // MARK: - Images

    override func paste(_ sender: Any?) {
        guard acceptsImagePaste, let onPasteImageData else {
            super.paste(sender)
            return
        }
        let pasteboard = NSPasteboard.general
        if let data = pasteboard.data(forType: .png) {
            onPasteImageData(data, UTType.png.identifier)
            return
        }
        if let data = pasteboard.data(forType: .tiff) {
            onPasteImageData(data, UTType.tiff.identifier)
            return
        }
        if let urls = pasteboard.readObjects(forClasses: [NSURL.self]) as? [URL],
           let fileURL = urls.first(where: { (try? $0.resourceValues(forKeys: [.contentTypeKey]))?.contentType?.conforms(to: .image) ?? false }) {
            // A separate read, so an unreadable image reports a failure instead of falling through to pasting its path.
            do {
                let data = try Data(contentsOf: fileURL)
                let uti = (try? fileURL.resourceValues(forKeys: [.contentTypeKey]))?.contentType?.identifier
                    ?? UTType.image.identifier
                onPasteImageData(data, uti)
            } catch {
                onPasteImageFailed?(error.localizedDescription)
            }
            return
        }
        super.paste(sender)
    }
}
