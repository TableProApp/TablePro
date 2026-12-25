//
//  FilterValueTextField.swift
//  TablePro
//

import AppKit
import Combine
import os
import SwiftUI

enum FilterCompletionSource {
    case staticValues([String])
    case sqlTokens(RawSQLFilterCompletionProvider)

    // Brackets and quotes auto-pair only where the field holds a SQL condition, not a literal value.
    var isSQLTokens: Bool {
        if case .sqlTokens = self { return true }
        return false
    }
}

struct FilterFocusState: Equatable {
    private(set) var claimedId: UUID?

    mutating func claimFocus(requestedId: UUID?, identity: UUID) -> Bool {
        guard requestedId == identity, claimedId != identity else { return false }
        claimedId = identity
        return true
    }

    mutating func markFocused(_ identity: UUID) {
        claimedId = identity
    }

    mutating func releaseFocus() {
        claimedId = nil
    }
}

struct FilterValueTextField: NSViewRepresentable {
    @Binding var text: String
    @Binding var focusedId: UUID?
    let identity: UUID
    var placeholder: String = ""
    var completionSource: FilterCompletionSource = .staticValues([])
    var allowsMultiLine: Bool = false
    var isMonospaced: Bool = false
    var onSubmit: () -> Void = {}
    var onCancel: () -> Void = {}
    var onApplyAlone: (() -> Void)?

    nonisolated static func suggestions(for input: String, in completions: [String]) -> [String] {
        guard !input.isEmpty else { return [] }
        let needle = input.lowercased()
        let matches = completions.filter { $0.lowercased().hasPrefix(needle) }
        if matches.count == 1, matches[0].lowercased() == needle {
            return []
        }
        return matches
    }

    nonisolated static func splice(
        into current: String,
        range: NSRange,
        insertText: String,
        cursorOffset: Int? = nil
    ) -> (text: String, caret: Int)? {
        let ns = current as NSString
        guard range.location >= 0, range.location + range.length <= ns.length else { return nil }
        let offset = cursorOffset ?? (insertText as NSString).length
        let caret = range.location + min(max(offset, 0), (insertText as NSString).length)
        return (ns.replacingCharacters(in: range, with: insertText), caret)
    }

    enum SuggestionCommandOutcome: Equatable {
        case moveSelection(Int)
        case accept(submitting: Bool)
        case acceptFirst
        case consume
        case passThrough
    }

    // Return means "apply this filter", so it accepts only a row the reader picked; Tab accepts the first
    // match with nothing picked, as the query editor does. While a token request is still in flight the
    // shown rows are from the previous keystroke: the list owns no key until they are fresh, so Tab and
    // the arrows are consumed rather than acting on, or moving focus past, a stale popover.
    nonisolated static func suggestionCommandOutcome(
        for commandSelector: Selector,
        itemsAreFresh: Bool,
        hasSelection: Bool,
        hasFirstItem: Bool,
        submitsOnAccept: Bool
    ) -> SuggestionCommandOutcome {
        switch commandSelector {
        case #selector(NSResponder.moveDown(_:)):
            return itemsAreFresh ? .moveSelection(1) : .consume
        case #selector(NSResponder.moveUp(_:)):
            return itemsAreFresh ? .moveSelection(-1) : .consume
        case #selector(NSResponder.insertNewline(_:)):
            guard itemsAreFresh, hasSelection else { return .passThrough }
            return .accept(submitting: submitsOnAccept)
        case #selector(NSResponder.insertTab(_:)):
            guard itemsAreFresh else { return .consume }
            if hasSelection { return .accept(submitting: false) }
            return hasFirstItem ? .acceptFirst : .passThrough
        default: return .passThrough
        }
    }

    enum CompletionCurrency: Equatable {
        case current
        // A newer request is in flight; the shown rows resolve when it lands, so hold the keys briefly.
        case stalePending
        // The caret left where the rows apply; the list is obsolete and the keys act normally.
        case caretMoved
    }

    // A static list carries no caret, so only its generation counts; a token list is pinned to the caret
    // it was computed for, so a move off it makes the list obsolete rather than merely in flight.
    nonisolated static func completionCurrency(
        presentedGeneration: Int?,
        generation: Int,
        presentedCaret: Int?,
        currentCaret: Int?
    ) -> CompletionCurrency {
        guard presentedGeneration == generation else { return .stalePending }
        guard let presentedCaret else { return .current }
        return currentCaret == presentedCaret ? .current : .caretMoved
    }

    struct PairEdit: Equatable {
        let range: NSRange
        let replacement: String
        let selection: NSRange
    }

    nonisolated private static let bracketPairs: [(open: String, close: String)] = [
        ("(", ")"), ("[", "]"), ("{", "}"), ("\"", "\""), ("'", "'")
    ]

    // Pair and step over brackets and quotes the way a code editor does, for the raw-SQL field. Typing an
    // opener inserts its closer, wrapping any selection; typing a closer, or a second quote, that already
    // sits under the caret steps over it. Returns nil to let the keystroke insert normally.
    nonisolated static func autoPair(in text: NSString, selection: NSRange, typed: String) -> PairEdit? {
        guard typed.count == 1, selection.location != NSNotFound,
              selection.location + selection.length <= text.length else { return nil }
        let caretEnd = selection.location + selection.length
        let next: String? = caretEnd < text.length
            ? text.substring(with: NSRange(location: caretEnd, length: 1)) : nil

        if selection.length == 0, next == typed, bracketPairs.contains(where: { $0.close == typed }) {
            return PairEdit(
                range: NSRange(location: selection.location, length: 0),
                replacement: "",
                selection: NSRange(location: selection.location + 1, length: 0)
            )
        }

        guard let pair = bracketPairs.first(where: { $0.open == typed }) else { return nil }

        if selection.length > 0 {
            let selected = text.substring(with: selection)
            return PairEdit(
                range: selection,
                replacement: pair.open + selected + pair.close,
                selection: NSRange(location: selection.location + 1, length: selection.length)
            )
        }

        return PairEdit(
            range: NSRange(location: selection.location, length: 0),
            replacement: pair.open + pair.close,
            selection: NSRange(location: selection.location + 1, length: 0)
        )
    }

    // Backspace that removes an empty pair whole: a caret between an opener and its own closer deletes both.
    nonisolated static func deletePair(in text: NSString, selection: NSRange) -> PairEdit? {
        guard selection.length == 0, selection.location > 0, selection.location < text.length else { return nil }
        let before = text.substring(with: NSRange(location: selection.location - 1, length: 1))
        let after = text.substring(with: NSRange(location: selection.location, length: 1))
        guard bracketPairs.contains(where: { $0.open == before && $0.close == after }) else { return nil }
        return PairEdit(
            range: NSRange(location: selection.location - 1, length: 2),
            replacement: "",
            selection: NSRange(location: selection.location - 1, length: 0)
        )
    }

    // Matches the query editor's panel: Down enters at the first row, Up at the last, both clamp.
    nonisolated static func selection(
        movedBy delta: Int,
        from current: Int?,
        count: Int
    ) -> Int? {
        guard count > 0 else { return nil }
        guard let current else { return delta > 0 ? 0 : count - 1 }
        return max(0, min(count - 1, current + delta))
    }

    enum EscapeOutcome: Equatable {
        case dismissPopup
        case consume
        case closeBar
    }

    nonisolated static func escapeOutcome(popupVisible: Bool, recentlyDismissedPopup: Bool) -> EscapeOutcome {
        if popupVisible { return .dismissPopup }
        if recentlyDismissedPopup { return .consume }
        return .closeBar
    }

    // Return or keypad Enter with Option and Command and no other modifier key; Caps Lock and fn do not count.
    nonisolated static func isApplyAloneKey(characters: String?, modifierFlags: NSEvent.ModifierFlags) -> Bool {
        guard characters == "\r" || characters == "\u{3}" else { return false }
        return modifierFlags.intersection([.command, .option, .control, .shift]) == [.command, .option]
    }

    // A row lines its pop-ups up against one line of this field, whatever control holds its value.
    static func singleLineHeight(for controlSize: NSControl.ControlSize) -> CGFloat {
        if let height = singleLineHeights[controlSize] { return height }
        let field = NSTextField()
        field.bezelStyle = .roundedBezel
        applyFont(to: field, controlSize: controlSize)
        let height = field.intrinsicContentSize.height
        singleLineHeights[controlSize] = height
        return height
    }

    private static var singleLineHeights: [NSControl.ControlSize: CGFloat] = [:]

    // A rounded field wraps only on some macOS versions (measured: one line before 26); one that cannot
    // wrap ends a long condition in an ellipsis rather than cutting it off mid-clause.
    private static let roundedFieldWraps: Bool = {
        let field = NSTextField()
        field.bezelStyle = .roundedBezel
        applyFont(to: field, controlSize: .small)
        field.usesSingleLineMode = false
        field.cell?.wraps = true
        field.cell?.isScrollable = false
        field.stringValue = String(repeating: "condition ", count: 20)
        let bounds = NSRect(x: 0, y: 0, width: 120, height: CGFloat.greatestFiniteMagnitude)
        let wrapped = field.cell?.cellSize(forBounds: bounds).height ?? 0
        return wrapped > singleLineHeight(for: .small) * 1.5
    }()

    // Two fields of one row each need an identity, or focusing one makes the other claim focus.
    nonisolated static func secondFieldIdentity(for identity: UUID) -> UUID {
        var bytes = identity.uuid
        bytes.0 ^= 0xFF
        return UUID(uuid: bytes)
    }

    // SwiftUI sets a hosted control's size from the environment, so the font follows it rather than
    // keeping a fixed size that mismatched the pop-ups beside it.
    private static func applyFont(to field: NSTextField, controlSize: NSControl.ControlSize, isMonospaced: Bool = false) {
        field.controlSize = controlSize
        let size = NSFont.systemFontSize(for: controlSize)
        field.font = isMonospaced ? .monospacedSystemFont(ofSize: size, weight: .regular) : .systemFont(ofSize: size)
    }

    private static func controlSize(of environment: EnvironmentValues) -> NSControl.ControlSize {
        switch environment.controlSize {
        case .mini: .mini
        case .small: .small
        case .large: .large
        default: .regular
        }
    }

    func makeNSView(context: Context) -> NSTextField {
        let textField = SubstitutionDisabledTextField()
        textField.bezelStyle = .roundedBezel
        Self.applyFont(to: textField, controlSize: Self.controlSize(of: context.environment), isMonospaced: isMonospaced)
        textField.placeholderString = placeholder
        textField.delegate = context.coordinator
        textField.stringValue = text
        textField.setAutoPairsBrackets(completionSource.isSQLTokens)

        if allowsMultiLine, Self.roundedFieldWraps {
            textField.usesSingleLineMode = false
            textField.cell?.wraps = true
            textField.cell?.isScrollable = false
            textField.lineBreakMode = .byWordWrapping
            textField.maximumNumberOfLines = 0
        } else if allowsMultiLine {
            textField.usesSingleLineMode = false
            textField.lineBreakMode = .byTruncatingTail
        } else {
            textField.lineBreakMode = .byTruncatingTail
        }

        textField.owner = context.coordinator
        context.coordinator.textField = textField
        context.coordinator.text = $text
        context.coordinator.focusedId = $focusedId
        context.coordinator.identity = identity
        context.coordinator.completionSource = completionSource
        context.coordinator.onSubmit = onSubmit
        context.coordinator.onCancel = onCancel
        context.coordinator.onApplyAlone = onApplyAlone

        return textField
    }

    func updateNSView(_ textField: NSTextField, context: Context) {
        context.coordinator.text = $text
        context.coordinator.focusedId = $focusedId
        context.coordinator.identity = identity
        context.coordinator.completionSource = completionSource
        context.coordinator.onSubmit = onSubmit
        context.coordinator.onCancel = onCancel
        context.coordinator.onApplyAlone = onApplyAlone
        context.coordinator.textField = textField

        let controlSize = Self.controlSize(of: context.environment)
        if textField.font?.pointSize != NSFont.systemFontSize(for: controlSize)
            || textField.font?.fontDescriptor.symbolicTraits.contains(.monoSpace) != isMonospaced {
            Self.applyFont(to: textField, controlSize: controlSize, isMonospaced: isMonospaced)
        }
        textField.placeholderString = placeholder
        // The completion provider can arrive after the first layout, so resolve pairing on every update.
        (textField as? SubstitutionDisabledTextField)?.setAutoPairsBrackets(completionSource.isSQLTokens)

        let fieldEditor = textField.currentEditor() as? NSTextView
        if fieldEditor?.hasMarkedText() != true,
           textField.stringValue != text {
            if let field = textField as? SubstitutionDisabledTextField {
                field.setExternalText(text)
            } else {
                textField.stringValue = text
            }
        }

        context.coordinator.focusIfRequested()
    }

    // A wrapping field's intrinsic height is one line, so a long condition wrapped out of sight.
    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSTextField, context: Context) -> CGSize? {
        guard allowsMultiLine, Self.roundedFieldWraps,
              let width = proposal.width, width.isFinite, width > 0,
              let cell = nsView.cell?.copy() as? NSCell else { return nil }
        cell.stringValue = text
        let bounds = NSRect(x: 0, y: 0, width: width, height: .greatestFiniteMagnitude)
        let height = max(cell.cellSize(forBounds: bounds).height, nsView.intrinsicContentSize.height)
        return CGSize(width: width, height: ceil(height))
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(
            text: $text,
            focusedId: $focusedId,
            identity: identity,
            completionSource: completionSource,
            onSubmit: onSubmit,
            onCancel: onCancel
        )
    }

    @MainActor
    final class Coordinator: NSObject, NSTextFieldDelegate, NSPopoverDelegate {
        var text: Binding<String>
        var focusedId: Binding<UUID?>
        var identity: UUID
        var completionSource: FilterCompletionSource
        var onSubmit: () -> Void
        var onCancel: () -> Void
        var onApplyAlone: (() -> Void)?
        weak var textField: NSTextField?

        private let suggestionState = SuggestionState()
        private var suggestionPopover: NSPopover?
        private var focusState = FilterFocusState()
        private let windowKeyObserver = OSAllocatedUnfairLock<(any NSObjectProtocol)?>(uncheckedState: nil)
        private var latestReplacementRange: NSRange?
        private var completionGeneration = 0
        // The generation whose items the popover is currently showing, so a request in flight does not
        // let Tab or the arrows act on rows from the previous keystroke.
        private var presentedItemsGeneration: Int?
        // The caret those items were computed for; a move away from it makes them stale (nil for a static
        // list, where the whole value is replaced and the caret does not matter).
        private var presentedCaret: Int?
        private var escapeDismissedPopup = false
        private static let completionDebounce: UInt64 = 50_000_000

        private var submitsOnAccept: Bool {
            if case .staticValues = completionSource { return true }
            return false
        }

        init(
            text: Binding<String>,
            focusedId: Binding<UUID?>,
            identity: UUID,
            completionSource: FilterCompletionSource,
            onSubmit: @escaping () -> Void,
            onCancel: @escaping () -> Void
        ) {
            self.text = text
            self.focusedId = focusedId
            self.identity = identity
            self.completionSource = completionSource
            self.onSubmit = onSubmit
            self.onCancel = onCancel
        }

        func focusIfRequested() {
            guard let textField,
                  let window = textField.window,
                  focusState.claimFocus(requestedId: focusedId.wrappedValue, identity: identity) else { return }
            if window.firstResponder !== textField.currentEditor() {
                window.makeFirstResponder(textField)
            }
        }

        func handleBecameFirstResponder() {
            focusState.markFocused(identity)
            if focusedId.wrappedValue != identity {
                focusedId.wrappedValue = identity
            }
        }

        func handleResignedFirstResponder() {
            focusState.releaseFocus()
            if focusedId.wrappedValue == identity {
                focusedId.wrappedValue = nil
            }
        }

        func startObservingWindowKeyStatus(for window: NSWindow) {
            stopObservingWindowKeyStatus()
            let observer = NotificationCenter.default.addObserver(
                forName: NSWindow.didResignKeyNotification,
                object: window,
                queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.handleResignedFirstResponder()
                }
            }
            windowKeyObserver.withLockUnchecked { $0 = observer }
        }

        func stopObservingWindowKeyStatus() {
            guard let token = windowKeyObserver.withLockUnchecked({ $0 }) else { return }
            NotificationCenter.default.removeObserver(token)
            windowKeyObserver.withLockUnchecked { $0 = nil }
        }

        deinit {
            if let token = windowKeyObserver.withLockUnchecked({ $0 }) {
                NotificationCenter.default.removeObserver(token)
            }
        }

        func controlTextDidChange(_ notification: Notification) {
            guard let textField = notification.object as? NSTextField else { return }
            escapeDismissedPopup = false
            text.wrappedValue = textField.stringValue
            updateSuggestions(for: textField)
        }

        func controlTextDidEndEditing(_ notification: Notification) {
            dismissSuggestions()
        }

        func control(
            _ control: NSControl,
            textView: NSTextView,
            doCommandBy commandSelector: Selector
        ) -> Bool {
            if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
                handleEscape()
                return true
            }
            escapeDismissedPopup = false

            if suggestionPopover != nil, handleSuggestionCommand(commandSelector) {
                return true
            }
            if commandSelector == #selector(NSResponder.insertNewline(_:)) {
                dismissSuggestions()
                onSubmit()
                return true
            }
            if commandSelector == #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)) {
                textView.insertNewlineIgnoringFieldEditor(nil)
                text.wrappedValue = textView.string
                return true
            }
            return false
        }

        func handleKeyEquivalent(_ event: NSEvent) -> Bool {
            guard let onApplyAlone,
                  FilterValueTextField.isApplyAloneKey(
                      characters: event.charactersIgnoringModifiers,
                      modifierFlags: event.modifierFlags
                  ) else { return false }
            dismissSuggestions()
            onApplyAlone()
            return true
        }

        // A semitransient popover closes on clicks elsewhere without telling its presenter, which then
        // routed Down and Return to a list no one could see.
        func popoverDidClose(_ notification: Notification) {
            guard let closed = notification.object as? NSPopover, closed === suggestionPopover else { return }
            suggestionPopover = nil
            // A click elsewhere closes the popover without telling us; invalidate any in-flight request so
            // it cannot reopen a popover the reader just dismissed.
            completionGeneration &+= 1
        }

        private func handleSuggestionCommand(_ commandSelector: Selector) -> Bool {
            // A list the caret has left is obsolete, not merely in flight: drop it and let the key act
            // normally, rather than consuming Tab and the arrows until something else clears the popup.
            if completionCurrency == .caretMoved {
                dismissSuggestions()
                return false
            }
            switch FilterValueTextField.suggestionCommandOutcome(
                for: commandSelector,
                itemsAreFresh: itemsAreFresh,
                hasSelection: suggestionState.selectedIndex != nil,
                hasFirstItem: !suggestionState.items.isEmpty,
                submitsOnAccept: submitsOnAccept
            ) {
            case .moveSelection(let delta):
                moveSelection(by: delta)
                return true
            case .accept(let submitting):
                acceptCurrentSelection(submitting: submitting)
                return true
            case .acceptFirst:
                acceptItem(at: 0, submitting: false)
                return true
            case .consume:
                return true
            case .passThrough:
                return false
            }
        }

        private var currentCaret: Int? {
            let selection = (textField?.currentEditor() as? NSTextView)?.selectedRange()
            return selection?.length == 0 ? selection?.location : nil
        }

        private var completionCurrency: FilterValueTextField.CompletionCurrency {
            FilterValueTextField.completionCurrency(
                presentedGeneration: presentedItemsGeneration,
                generation: completionGeneration,
                presentedCaret: presentedCaret,
                currentCaret: currentCaret
            )
        }

        // The shown rows apply only while the request that produced them is the latest and the caret is
        // still where they apply, so neither Tab nor a click accepts into a range the caret has left.
        private var itemsAreFresh: Bool { completionCurrency == .current }

        private func handleEscape() {
            switch FilterValueTextField.escapeOutcome(
                popupVisible: suggestionPopover != nil,
                recentlyDismissedPopup: escapeDismissedPopup
            ) {
            case .dismissPopup:
                escapeDismissedPopup = true
                dismissSuggestions()
            case .consume:
                escapeDismissedPopup = false
            case .closeBar:
                onCancel()
            }
        }

        private func updateSuggestions(for textField: NSTextField) {
            if let fieldEditor = textField.currentEditor() as? NSTextView,
               fieldEditor.hasMarkedText() {
                dismissSuggestions()
                return
            }
            switch completionSource {
            case .staticValues(let values):
                updateStaticSuggestions(for: textField, values: values)
            case .sqlTokens(let provider):
                updateTokenSuggestions(for: textField, provider: provider)
            }
        }

        private func updateStaticSuggestions(for textField: NSTextField, values: [String]) {
            guard !values.isEmpty else {
                dismissSuggestions()
                return
            }
            let input = text.wrappedValue
            guard !input.isEmpty else {
                dismissSuggestions()
                return
            }
            let filtered = FilterValueTextField.suggestions(for: input, in: values)
            guard !filtered.isEmpty else {
                dismissSuggestions()
                return
            }
            let items = filtered.map { SuggestionItem(label: $0, insertText: $0) }
            presentSuggestions(items, for: textField, replacementRange: nil, caret: nil)
        }

        private func updateTokenSuggestions(for textField: NSTextField, provider: RawSQLFilterCompletionProvider) {
            let fieldText = textField.stringValue
            guard !fieldText.isEmpty else {
                dismissSuggestions()
                return
            }
            let nsText = fieldText as NSString
            let editor = textField.currentEditor() as? NSTextView
            let cursor = min(editor?.selectedRange().location ?? nsText.length, nsText.length)

            completionGeneration &+= 1
            suggestionState.selectedIndex = nil
            let generation = completionGeneration
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: Self.completionDebounce)
                guard let self, self.completionGeneration == generation else { return }
                let result = await provider.completions(fieldText: fieldText, cursor: cursor)
                guard self.completionGeneration == generation else { return }
                guard let result else {
                    self.dismissSuggestions()
                    return
                }
                let items = result.items.map {
                    SuggestionItem(label: $0.label, insertText: $0.insertText, cursorOffset: $0.cursorOffset)
                }
                self.presentSuggestions(
                    items, for: textField, replacementRange: result.replacementRange, caret: cursor
                )
            }
        }

        private func presentSuggestions(
            _ items: [SuggestionItem],
            for textField: NSTextField,
            replacementRange: NSRange?,
            caret: Int?
        ) {
            latestReplacementRange = replacementRange
            presentedItemsGeneration = completionGeneration
            presentedCaret = caret
            if suggestionPopover != nil {
                suggestionState.items = items
                suggestionState.selectedIndex = nil
                return
            }
            showPopover(for: textField, items: items)
        }

        private func showPopover(for textField: NSTextField, items: [SuggestionItem]) {
            suggestionState.items = items
            suggestionState.selectedIndex = nil
            announceSuggestions(count: items.count, on: textField)

            let bounds = textField.bounds
            let state = suggestionState
            let dropdownWidth = max(textField.bounds.width, 160)
            let rowHeight: CGFloat = 22
            let visibleRows = min(items.count, 8)
            let dropdownHeight = CGFloat(visibleRows) * rowHeight + 8

            let popover = PopoverPresenter.show(
                relativeTo: bounds,
                of: textField,
                preferredEdge: .maxY,
                contentSize: NSSize(width: dropdownWidth, height: dropdownHeight)
            ) { [weak self] dismiss in
                SuggestionDropdownView(state: state) { selection in
                    self?.commit(item: selection, submitting: false)
                    dismiss()
                }
            }
            popover.delegate = self
            suggestionPopover = popover
        }

        // The list never takes focus, so without this announcement VoiceOver gives no sign it opened.
        private func announceSuggestions(count: Int, on textField: NSTextField) {
            guard count > 0 else { return }
            NSAccessibility.post(
                element: textField,
                notification: .announcementRequested,
                userInfo: [
                    .announcement: String(
                        format: String(localized: "%lld suggestions available, press Down Arrow to browse"),
                        Int64(count)
                    ),
                    .priority: NSAccessibilityPriorityLevel.medium.rawValue
                ]
            )
        }

        private func moveSelection(by delta: Int) {
            suggestionState.selectedIndex = FilterValueTextField.selection(
                movedBy: delta,
                from: suggestionState.selectedIndex,
                count: suggestionState.items.count
            )
        }

        private func acceptCurrentSelection(submitting: Bool) {
            let items = suggestionState.items
            guard let index = suggestionState.selectedIndex, index >= 0, index < items.count else {
                dismissSuggestions()
                if submitting { onSubmit() }
                return
            }
            commit(item: items[index], submitting: submitting)
        }

        private func acceptItem(at index: Int, submitting: Bool) {
            let items = suggestionState.items
            guard index >= 0, index < items.count else {
                dismissSuggestions()
                return
            }
            commit(item: items[index], submitting: submitting)
        }

        private func commit(item: SuggestionItem, submitting: Bool) {
            // Clicking a row reaches here without the keyboard path's freshness check, so guard it too: a
            // list the caret has left, or one a newer request has replaced, is dismissed, never spliced.
            guard itemsAreFresh else {
                dismissSuggestions()
                return
            }
            switch completionSource {
            case .staticValues:
                text.wrappedValue = item.insertText
                if let field = textField as? SubstitutionDisabledTextField {
                    field.commitCompletion(item.insertText)
                } else {
                    textField?.stringValue = item.insertText
                }
            case .sqlTokens:
                spliceTokenCompletion(item.insertText, cursorOffset: item.cursorOffset)
            }
            dismissSuggestions()
            if submitting {
                onSubmit()
            }
        }

        private func spliceTokenCompletion(_ insertText: String, cursorOffset: Int) {
            guard let textField, let range = latestReplacementRange,
                  let spliced = FilterValueTextField.splice(
                      into: textField.stringValue,
                      range: range,
                      insertText: insertText,
                      cursorOffset: cursorOffset
                  )
            else { return }

            text.wrappedValue = spliced.text
            // Through the field editor, so the splice is one undo step the reader can revert with ⌘Z while
            // editing continues (it is not an external change, so the session's history is kept).
            if let field = textField as? SubstitutionDisabledTextField,
               let editor = field.currentEditor() as? FilterFieldEditor {
                editor.replaceProgrammatically(range: range, with: insertText, caret: spliced.caret)
            } else {
                textField.stringValue = spliced.text
                (textField.currentEditor() as? NSTextView)?.selectedRange = NSRange(location: spliced.caret, length: 0)
            }
        }

        func dismissSuggestions() {
            completionGeneration &+= 1
            suggestionPopover?.close()
            suggestionPopover = nil
        }
    }

    final class SubstitutionDisabledTextField: NSTextField {
        weak var owner: Coordinator?

        // Its own field editor, so typing-undo lives in a manager apart from the window's (shared with the
        // grid) and the raw-SQL field can pair brackets and quotes.
        private(set) lazy var ownFieldEditor = FilterFieldEditor.make()

        override class var cellClass: AnyClass? {
            get { FilterTextFieldCell.self }
            set { super.cellClass = newValue }
        }

        func setAutoPairsBrackets(_ enabled: Bool) {
            ownFieldEditor.autoPairsBrackets = enabled
        }

        // A value set from outside the field (the binding changed elsewhere): replace it through the field
        // editor so typing-undo is not left pointing into text that changed under it, then drop that undo,
        // since an external change is not the user's typing to revert.
        func setExternalText(_ text: String) {
            replaceWholeValue(with: text)
            (currentEditor() as? FilterFieldEditor)?.endUndoSession()
        }

        // A completion the user accepted with Tab or Return: one undo action, kept on the history so ⌘Z
        // reverts the completion rather than the whole field going untouched.
        func commitCompletion(_ text: String) {
            replaceWholeValue(with: text)
        }

        private func replaceWholeValue(with text: String) {
            if let editor = currentEditor() as? FilterFieldEditor {
                editor.replaceProgrammatically(
                    range: NSRange(location: 0, length: (editor.string as NSString).length),
                    with: text,
                    caret: (text as NSString).length
                )
            } else {
                stringValue = text
            }
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let window {
                owner?.startObservingWindowKeyStatus(for: window)
            } else {
                owner?.stopObservingWindowKeyStatus()
            }
            owner?.focusIfRequested()
        }

        override func becomeFirstResponder() -> Bool {
            let result = super.becomeFirstResponder()
            if result {
                owner?.handleBecameFirstResponder()
            }
            return result
        }

        override func resignFirstResponder() -> Bool {
            let result = super.resignFirstResponder()
            if result {
                owner?.handleResignedFirstResponder()
            }
            return result
        }

        // The window offers key equivalents to every view, so only the field being edited may take one.
        override func performKeyEquivalent(with event: NSEvent) -> Bool {
            if currentEditor() != nil, owner?.handleKeyEquivalent(event) == true {
                return true
            }
            return super.performKeyEquivalent(with: event)
        }
    }

    // Holds no state: AppKit copies a cell bit for bit, so the field editor lives on the field.
    private final class FilterTextFieldCell: NSTextFieldCell {
        override func fieldEditor(for controlView: NSView) -> NSTextView? {
            (controlView as? SubstitutionDisabledTextField)?.ownFieldEditor
        }

        override func setUpFieldEditorAttributes(_ textObj: NSText) -> NSText {
            let editor = super.setUpFieldEditorAttributes(textObj)
            if let textView = editor as? NSTextView {
                textView.isAutomaticQuoteSubstitutionEnabled = false
                textView.isAutomaticDashSubstitutionEnabled = false
                textView.isAutomaticTextReplacementEnabled = false
                textView.isAutomaticSpellingCorrectionEnabled = false
            }
            return editor
        }

        override func endEditing(_ textObj: NSText) {
            (textObj as? FilterFieldEditor)?.endUndoSession()
            super.endEditing(textObj)
        }
    }

    // The window retargets Edit > Undo to the browse history (MainSplitViewController.undo). This editor is
    // first responder while the field is edited, so its own undo:/redo: take ⌘Z and ⇧⌘Z first, scoped to
    // the field; ChatComposerFieldEditor does the same. The session manager is cleared on end-editing, as a
    // typing action recorded against text AppKit empties would raise on undo (measured in ValueTextField).
    final class FilterFieldEditor: NSTextView {
        var autoPairsBrackets = false
        private let sessionUndoManager = UndoManager()

        override var undoManager: UndoManager? { sessionUndoManager }

        static func make() -> FilterFieldEditor {
            let editor = FilterFieldEditor()
            editor.isFieldEditor = true
            editor.allowsUndo = true
            editor.isAutomaticQuoteSubstitutionEnabled = false
            editor.isAutomaticDashSubstitutionEnabled = false
            editor.isAutomaticTextReplacementEnabled = false
            editor.isAutomaticSpellingCorrectionEnabled = false
            return editor
        }

        func endUndoSession() {
            sessionUndoManager.removeAllActions()
        }

        @objc func undo(_ sender: Any?) {
            sessionUndoManager.undo()
        }

        @objc func redo(_ sender: Any?) {
            sessionUndoManager.redo()
        }

        override func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
            switch menuItem.action {
            case #selector(undo(_:)):
                Self.setTitle(sessionUndoManager.undoMenuItemTitle, on: menuItem)
                return sessionUndoManager.canUndo
            case #selector(redo(_:)):
                Self.setTitle(sessionUndoManager.redoMenuItemTitle, on: menuItem)
                return sessionUndoManager.canRedo
            default:
                return super.validateMenuItem(menuItem)
            }
        }

        // A title write re-lays out an open menu and cancels its tracking.
        private static func setTitle(_ title: String, on menuItem: NSMenuItem) {
            guard menuItem.title != title else { return }
            menuItem.title = title
        }

        override func insertText(_ string: Any, replacementRange: NSRange) {
            guard autoPairsBrackets, !hasMarkedText(),
                  let typed = (string as? String) ?? (string as? NSAttributedString)?.string,
                  let edit = FilterValueTextField.autoPair(
                      in: self.string as NSString, selection: selectedRange(), typed: typed
                  )
            else {
                super.insertText(string, replacementRange: replacementRange)
                return
            }
            apply(edit)
        }

        override func deleteBackward(_ sender: Any?) {
            guard autoPairsBrackets, !hasMarkedText(),
                  let edit = FilterValueTextField.deletePair(in: self.string as NSString, selection: selectedRange())
            else {
                super.deleteBackward(sender)
                return
            }
            apply(edit)
        }

        // Through the superclass editing path, so each pair is one undo step, the control's delegate
        // (controlTextDidChange → the text binding) fires, and the begin-editing AppKit does inside
        // insertText is not skipped. A step-over moves the caret; an empty pair deletes the selection.
        private func apply(_ edit: FilterValueTextField.PairEdit) {
            if edit.replacement.isEmpty {
                if edit.range.length > 0 {
                    setSelectedRange(edit.range)
                    super.deleteBackward(nil)
                }
                setSelectedRange(edit.selection)
                return
            }
            super.insertText(edit.replacement, replacementRange: edit.range)
            setSelectedRange(edit.selection)
        }

        // A completion commit or external value: bypasses the pairing in insertText, one native edit.
        func replaceProgrammatically(range: NSRange, with text: String, caret: Int) {
            if text.isEmpty {
                if range.length > 0 {
                    setSelectedRange(range)
                    super.deleteBackward(nil)
                }
            } else {
                super.insertText(text, replacementRange: range)
            }
            setSelectedRange(NSRange(location: caret, length: 0))
        }
    }

    private struct SuggestionItem: Equatable {
        let label: String
        let insertText: String
        // Relative to the insertion start, so a function completion parks the caret between its parentheses.
        let cursorOffset: Int

        init(label: String, insertText: String, cursorOffset: Int? = nil) {
            self.label = label
            self.insertText = insertText
            self.cursorOffset = cursorOffset ?? (insertText as NSString).length
        }
    }

    @MainActor
    private final class SuggestionState: ObservableObject {
        @Published var items: [SuggestionItem] = []
        @Published var selectedIndex: Int?
    }

    private struct SuggestionDropdownView: View {
        @ObservedObject var state: SuggestionState
        let onSelect: (SuggestionItem) -> Void

        var body: some View {
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(state.items.enumerated()), id: \.offset) { index, item in
                            Text(item.label)
                                .font(.callout)
                                .lineLimit(1)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 3)
                                .foregroundStyle(
                                    state.selectedIndex == index
                                        ? Color.emphasizedSelectionLabel
                                        : Color.primary
                                )
                                .background(
                                    state.selectedIndex == index
                                        ? Color(nsColor: .selectedContentBackgroundColor)
                                        : Color.clear
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 4))
                                .contentShape(Rectangle())
                                .onTapGesture { onSelect(item) }
                                .id(index)
                                .accessibilityElement(children: .ignore)
                                .accessibilityLabel(item.label)
                                .accessibilityAddTraits(
                                    state.selectedIndex == index ? [.isButton, .isSelected] : .isButton
                                )
                                .accessibilityAction { onSelect(item) }
                        }
                    }
                    .padding(4)
                }
                .focusable(false)
                .onChange(of: state.selectedIndex) { newIndex in
                    guard let newIndex else { return }
                    withMotion(.easeOut(duration: 0.1)) {
                        proxy.scrollTo(newIndex, anchor: .center)
                    }
                }
            }
        }
    }
}
