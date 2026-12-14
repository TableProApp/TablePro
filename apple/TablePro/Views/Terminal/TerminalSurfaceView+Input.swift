import AppKit
import Carbon.HIToolbox
import TableProFFI

// Keys follow AppKit's text input path, so dead keys and input methods compose before the program sees text; the rest
// reaches the core's key encoder with the physical key, as the program's keyboard protocol wants.
extension TerminalSurfaceView: @preconcurrency NSTextInputClient {
    override func keyDown(with event: NSEvent) {
        guard session.isRunning else { return }
        var translationFlags = event.modifierFlags
        if TerminalPreferences.usesOptionAsMeta(), translationFlags.contains(.option) {
            translationFlags.remove(.option)
        }
        let translation = translationFlags == event.modifierFlags ? event : NSEvent.keyEvent(
            with: event.type,
            location: event.locationInWindow,
            modifierFlags: translationFlags,
            timestamp: event.timestamp,
            windowNumber: event.windowNumber,
            context: nil,
            characters: event.characters(byApplyingModifiers: translationFlags) ?? "",
            charactersIgnoringModifiers: event.charactersIgnoringModifiers ?? "",
            isARepeat: event.isARepeat,
            keyCode: event.keyCode
        ) ?? event
        let action: TerminalKeyAction = event.isARepeat ? .repeat : .press
        keyTextAccumulator = []
        defer { keyTextAccumulator = nil }
        let markedBefore = markedText.length > 0
        let layoutBefore = markedBefore ? nil : Self.keyboardLayout()

        interpretKeyEvents([translation])

        // An input method that switched the layout took the key.
        if !markedBefore, layoutBefore != Self.keyboardLayout() {
            return
        }
        let composing = markedText.length > 0 || markedBefore
        let committed = keyTextAccumulator ?? []
        if markedBefore, !committed.isEmpty {
            for text in committed where !TerminalKeyRouting.suppressesComposingControl(text, composing: composing) {
                returnToPrompt()
                _ = session.core.writeText(text: text)
            }
            if TerminalKeyRouting.replaysAfterCommit(keyCode: event.keyCode, flags: translation.modifierFlags) {
                send(action, event: event, translationFlags: translationFlags, text: nil, composing: false)
            }
            return
        }
        if !committed.isEmpty {
            for text in committed where !TerminalKeyRouting.suppressesComposingControl(text, composing: composing) {
                send(action, event: event, translationFlags: translationFlags, text: text, composing: false)
            }
        } else {
            guard !TerminalKeyRouting.suppressesComposingControl(event.characters, composing: composing) else { return }
            send(action, event: event, translationFlags: translationFlags, text: Self.characters(of: translation), composing: composing)
        }
    }

    override func keyUp(with event: NSEvent) {
        guard session.isRunning else { return }
        send(.release, event: event, translationFlags: event.modifierFlags, text: nil, composing: false)
    }

    // Only a program whose keyboard protocol asks for every key event gets anything from these.
    override func flagsChanged(with event: NSEvent) {
        super.flagsChanged(with: event)
        updateLinkCursor()
        guard session.isRunning, let action = TerminalKeyRouting.modifierAction(keyCode: event.keyCode, flags: event.modifierFlags)
        else { return }
        send(
            action, event: event, translationFlags: event.modifierFlags, text: nil, composing: false, unshifted: nil,
            returnsToPrompt: false
        )
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard event.type == .keyDown, window?.firstResponder === self else { return false }
        guard !event.modifierFlags.intersection([.command, .control]).isEmpty else { return false }
        let claims = TerminalKeyRouting.enabledMenuItem(for: event, in: NSApp.mainMenu) != nil
        switch TerminalKeyRouting.keyEquivalentRoute(modifiers: event.modifierFlags, menuClaims: claims) {
        case .terminal?:
            keyDown(with: event)
            return true
        case .menu?, nil:
            return false
        }
    }

    // AppKit's Emacs bindings would beep or move a caret the terminal has no use for; the program reads those keys.
    override func doCommand(by selector: Selector) {}

    func send(
        _ action: TerminalKeyAction,
        event: NSEvent,
        translationFlags: NSEvent.ModifierFlags,
        text: String?,
        composing: Bool
    ) {
        let unshifted = event.characters(byApplyingModifiers: [])?.unicodeScalars.first.map(\.value)
        send(action, event: event, translationFlags: translationFlags, text: text, composing: composing, unshifted: unshifted)
    }

    // A flags-changed event carries no characters, so it passes no unshifted one.
    func send(
        _ action: TerminalKeyAction,
        event: NSEvent,
        translationFlags: NSEvent.ModifierFlags,
        text: String?,
        composing: Bool,
        unshifted: UInt32?,
        returnsToPrompt: Bool = true
    ) {
        if returnsToPrompt, action != .release {
            returnToPrompt()
        }
        let key = TerminalKeyEvent(
            key: terminalKeyCodes[event.keyCode] ?? 0,
            mods: TerminalKeyRouting.mods(event.modifierFlags),
            consumedMods: TerminalKeyRouting.mods(translationFlags.subtracting([.control, .command])),
            action: action,
            text: text,
            unshifted: unshifted,
            composing: composing,
            win32: nil
        )
        _ = session.core.key(event: key)
    }

    private static func characters(of event: NSEvent) -> String? {
        guard let characters = event.characters else { return nil }
        if characters.unicodeScalars.count == 1, let scalar = characters.unicodeScalars.first {
            if scalar.value < 0x20 {
                return event.characters(byApplyingModifiers: event.modifierFlags.subtracting(.control))
            }
            // The private-use range AppKit gives arrows and function keys, which the key itself names.
            if (0xF700...0xF8FF).contains(scalar.value) {
                return nil
            }
        }
        return characters
    }

    private static func keyboardLayout() -> String? {
        guard let source = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue(),
              let pointer = TISGetInputSourceProperty(source, kTISPropertyInputSourceID)
        else { return nil }
        return Unmanaged<CFString>.fromOpaque(pointer).takeUnretainedValue() as String
    }

    // MARK: NSTextInputClient

    func insertText(_ string: Any, replacementRange: NSRange) {
        let text = (string as? NSAttributedString)?.string ?? (string as? String) ?? ""
        unmarkText()
        if keyTextAccumulator != nil {
            keyTextAccumulator?.append(text)
            return
        }
        if !text.isEmpty, session.isRunning {
            returnToPrompt()
            _ = session.core.writeText(text: text)
        }
    }

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        if let attributed = string as? NSAttributedString {
            markedText = NSMutableAttributedString(attributedString: attributed)
        } else if let plain = string as? String {
            markedText = NSMutableAttributedString(string: plain)
        }
        markedSelection = selectedRange
        placePreedit()
    }

    func unmarkText() {
        guard markedText.length > 0 else { return }
        markedSelection = NSRange(location: 0, length: 0)
        markedText.mutableString.setString("")
        placePreedit()
        requestFrame()
    }

    // Within the marked text while an input method composes; the terminal has no text of its own to select.
    func selectedRange() -> NSRange {
        markedText.length > 0 ? markedSelection : NSRange(location: 0, length: 0)
    }

    func markedRange() -> NSRange {
        markedText.length > 0 ? NSRange(location: 0, length: markedText.length) : NSRange(location: NSNotFound, length: 0)
    }

    func hasMarkedText() -> Bool {
        markedText.length > 0
    }

    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? {
        nil
    }

    func validAttributesForMarkedText() -> [NSAttributedString.Key] {
        []
    }

    func characterIndex(for point: NSPoint) -> Int {
        NSNotFound
    }

    // The cursor's cell on screen, where an input method puts its candidates.
    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        var rect = cellRect(x: cursor?.x ?? 0, y: cursor?.y ?? 0, width: 1)
        if range.length == 0 {
            rect.origin.x += metrics.cellWidth * CGFloat(range.location)
            rect.size.width = 0
        }
        let inWindow = convert(rect, to: nil)
        return window?.convertToScreen(inWindow) ?? inWindow
    }
}
