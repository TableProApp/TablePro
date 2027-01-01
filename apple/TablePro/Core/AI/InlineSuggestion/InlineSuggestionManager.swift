//
//  InlineSuggestionManager.swift
//  TablePro
//

@preconcurrency import AppKit
import os
import TableProEditorKit
import TableProTextEngine

@MainActor
final class InlineSuggestionManager {
    // MARK: - Properties

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "InlineSuggestion")

    private weak var controller: TextViewController?
    private let renderer = GhostTextRenderer()
    private var sourceResolver: (@MainActor () -> InlineSuggestionSource?)?
    private var currentSuggestion: InlineSuggestion?
    private var suggestionOffset: Int = 0
    private var debounceTask: Task<Void, Never>?
    private var requestTask: Task<Void, Never>?
    private(set) var isEditorFocused = false
    private var isUninstalled = false

    deinit {
    }

    // MARK: - Install / Uninstall

    func install(
        controller: TextViewController,
        sourceResolver: @escaping @MainActor () -> InlineSuggestionSource?
    ) {
        self.controller = controller
        self.sourceResolver = sourceResolver
        renderer.install(controller: controller)
    }

    func editorDidFocus() {
        guard !isEditorFocused else { return }
        isEditorFocused = true
    }

    func editorDidBlur() {
        guard isEditorFocused else { return }
        isEditorFocused = false
        dismissSuggestion()
    }

    func uninstall() {
        guard !isUninstalled else { return }
        isUninstalled = true
        isEditorFocused = false

        debounceTask?.cancel()
        debounceTask = nil
        requestTask?.cancel()
        requestTask = nil

        renderer.uninstall()

        sourceResolver = nil
        controller = nil
    }

    // MARK: - Text Change Handling

    func handleTextChange() {
        dismissSuggestion()
        scheduleSuggestion()
    }

    func handleSelectionChange() {
        guard currentSuggestion != nil else { return }
        guard let controller else { return }

        let cursorOffset = controller.cursorPositions.first?.range.location ?? NSNotFound
        if cursorOffset != suggestionOffset {
            dismissSuggestion()
        }
    }

    // A suggestion still on its way was asked for at the old place, and the next key asks again.
    func textDidShift(_ shift: PositionShift) {
        requestTask?.cancel()
        requestTask = nil
        guard let suggestion = currentSuggestion else { return }
        let replaced = suggestion.replacementRange ?? NSRange(location: suggestionOffset, length: 0)
        guard !shift.touches(replaced), !shift.touches(NSRange(location: suggestionOffset, length: 0)) else {
            dismissSuggestion()
            return
        }
        suggestionOffset = shift.moved(suggestionOffset, .before)
        currentSuggestion = InlineSuggestion(
            id: suggestion.id,
            text: suggestion.text,
            replacementRange: suggestion.replacementRange.map(shift.moved),
            replacementText: suggestion.replacementText
        )
        renderer.show(suggestion.text, at: suggestionOffset)
    }

    // MARK: - Suggestion Scheduling

    private func scheduleSuggestion() {
        debounceTask?.cancel()
        guard isEnabled() else { return }

        let delay = Duration.milliseconds(AppSettingsManager.shared.ai.clampedInlineSuggestionDebounceMs)
        debounceTask = Task { @MainActor [weak self] in
            do {
                try await Task.sleep(for: delay)
            } catch {
                return
            }
            guard !Task.isCancelled, let self else { return }
            self.requestSuggestion()
        }
    }

    private func isEnabled() -> Bool {
        guard let source = sourceResolver?() else { return false }
        guard source.isAvailable else { return false }
        guard let controller else { return false }
        guard let textView = controller.textView else { return false }
        guard textView.window?.firstResponder === textView else { return false }
        guard !textView.hasMarkedText() else { return false }
        guard let cursor = controller.cursorPositions.first,
              cursor.range.length == 0 else { return false }

        return textView.textStorage.length > 0
    }

    // MARK: - Request

    internal func requestSuggestion() {
        guard isEnabled() else { return }
        guard let source = sourceResolver?() else { return }
        guard let controller, let textView = controller.textView else { return }

        let cursorOffset = controller.cursorPositions.first?.range.location ?? 0
        guard cursorOffset > 0 else { return }

        let fullText = textView.string
        let nsText = fullText as NSString
        let textBefore = nsText.substring(to: min(cursorOffset, nsText.length))

        let (line, character) = Self.computeLineCharacter(text: nsText, offset: cursorOffset)

        let context = SuggestionContext(
            textBefore: textBefore,
            fullText: fullText,
            cursorOffset: cursorOffset,
            cursorLine: line,
            cursorCharacter: character
        )

        let requestedFromIdentity = source.sourceIdentity

        requestTask?.cancel()
        requestTask = Task { @MainActor [weak self] in
            guard let self else { return }
            self.suggestionOffset = cursorOffset

            do {
                guard let suggestion = try await source.requestSuggestion(context: context) else { return }
                guard !Task.isCancelled else { return }
                guard let activeIdentity = self.sourceResolver?()?.sourceIdentity,
                      activeIdentity == requestedFromIdentity else { return }
                guard !suggestion.text.isEmpty else { return }
                guard self.controller?.textView?.hasMarkedText() == false else { return }

                self.currentSuggestion = suggestion
                self.renderer.show(suggestion.text, at: cursorOffset)
                source.didShowSuggestion(suggestion)
            } catch {
                if !Task.isCancelled {
                    Self.logger.debug("Inline suggestion failed: \(error.localizedDescription)")
                }
            }
        }
    }

    // MARK: - Accept / Dismiss

    private func acceptSuggestion() {
        guard let suggestion = currentSuggestion,
              let textView = controller?.textView else { return }

        renderer.hide()
        currentSuggestion = nil

        if let range = suggestion.replacementRange {
            textView.replaceCharacters(in: range, with: suggestion.replacementText)
        } else {
            textView.replaceCharacters(
                in: NSRange(location: suggestionOffset, length: 0),
                with: suggestion.replacementText
            )
        }

        sourceResolver?()?.didAcceptSuggestion(suggestion)
    }

    func dismissSuggestion() {
        debounceTask?.cancel()
        debounceTask = nil
        requestTask?.cancel()
        requestTask = nil

        if let suggestion = currentSuggestion {
            sourceResolver?()?.didDismissSuggestion(suggestion)
        }

        renderer.hide()
        currentSuggestion = nil
    }

    // MARK: - Key Handling

    /// Called from the editor's single key-down chain rather than from a monitor of this manager's
    /// own. As one, its Tab raced the completion list's Tab and the editor's own indent with no
    /// defined order.
    ///
    /// Ghost text yields to an open completion list: that list is a surface the user is navigating
    /// and Tab belongs to its selection, so this claims Tab only when nothing else is showing.
    internal func consumesKeyDown(_ event: NSEvent) -> Bool {
        guard isEditorFocused, currentSuggestion != nil else { return false }

        guard let controller, let textView = controller.textView,
              event.window === textView.window,
              textView.window?.firstResponder === textView else { return false }

        /// Only a bare Tab accepts. Control-Tab switches tabs, Command-Tab switches apps and
        /// Shift-Tab outdents, and each of them arriving here with ghost text on screen used to
        /// insert the suggestion instead.
        guard event.keyCode == KeyCode.tab.rawValue,
              event.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty,
              !textView.hasMarkedText() else {
            dismissSuggestion()
            return false
        }
        guard !controller.isShowingCompletions else { return false }

        acceptSuggestion()
        return true
    }

    // MARK: - Helpers

    static func computeLineCharacter(text: NSString, offset: Int) -> (Int, Int) {
        var line = 0
        var lineStart = 0
        let length = text.length
        let target = min(offset, length)

        var i = 0
        while i < target {
            let ch = text.character(at: i)
            i += 1
            if ch == 0x0A {
                line += 1
                lineStart = i
            }
        }

        return (line, target - lineStart)
    }
}
