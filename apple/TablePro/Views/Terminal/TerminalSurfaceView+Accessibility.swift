import AppKit
import TableProFFI

// A text area over the core's text model of the frame the view shows, in UTF-16 as AppKit counts. The model does every
// conversion, so no offset here is the view's own.
extension TerminalSurfaceView {
    private var model: TerminalTextModel? {
        lastFrame == nil ? nil : reader?.textModel
    }

    override func isAccessibilityElement() -> Bool {
        true
    }

    override func accessibilityRole() -> NSAccessibility.Role? {
        .textArea
    }

    override func accessibilityLabel() -> String? {
        String(localized: "Terminal")
    }

    override func isAccessibilityFocused() -> Bool {
        window?.firstResponder === self
    }

    override func accessibilityValue() -> Any? {
        model?.string ?? ""
    }

    override func accessibilityNumberOfCharacters() -> Int {
        model?.utf16Count ?? 0
    }

    override func accessibilityVisibleCharacterRange() -> NSRange {
        NSRange(location: 0, length: accessibilityNumberOfCharacters())
    }

    override func accessibilityInsertionPointLineNumber() -> Int {
        guard let model, let caret = model.caret else { return 0 }
        return model.line(at: caret) ?? 0
    }

    override func accessibilitySelectedTextRange() -> NSRange {
        guard let model else { return NSRange(location: 0, length: 0) }
        if let selection = model.selection {
            return NSRange(location: selection.lowerBound, length: selection.count)
        }
        return NSRange(location: model.caret ?? model.utf16Count, length: 0)
    }

    override func accessibilitySelectedTextRanges() -> [NSValue]? {
        [NSValue(range: accessibilitySelectedTextRange())]
    }

    override func accessibilitySelectedText() -> String? {
        guard let model, let selection = model.selection else { return "" }
        return model.substring(selection)
    }

    override func accessibilityString(for range: NSRange) -> String? {
        guard range.location != NSNotFound, range.location >= 0 else { return nil }
        return model?.substring(range.location..<(range.location + range.length))
    }

    override func accessibilityAttributedString(for range: NSRange) -> NSAttributedString? {
        accessibilityString(for: range).map { NSAttributedString(string: $0) }
    }

    override func accessibilityLine(for index: Int) -> Int {
        model?.line(at: index) ?? 0
    }

    override func accessibilityRange(forLine line: Int) -> NSRange {
        guard let range = model?.lineRange(line) else { return NSRange(location: NSNotFound, length: 0) }
        return NSRange(location: range.lowerBound, length: range.count)
    }

    override func accessibilityRange(for index: Int) -> NSRange {
        guard let model, index >= 0, index < model.utf16Count else { return NSRange(location: NSNotFound, length: 0) }
        return (model.string as NSString).rangeOfComposedCharacterSequence(at: index)
    }

    override func accessibilityFrame(for range: NSRange) -> NSRect {
        guard let model, range.location != NSNotFound else { return .zero }
        let rects = model.cellRects(range.location..<(range.location + range.length))
        let union = rects
            .map { cellRect(x: $0.x, y: $0.y, width: $0.width) }
            .reduce(CGRect.null) { $0.union($1) }
        guard !union.isNull else { return .zero }
        return window?.convertToScreen(convert(union, to: nil)) ?? union
    }

    // One value change per 100 ms of output, and the new lines read out when a screen reader runs.
    func scheduleAccessibilityChange() {
        guard !accessibilityChangePending else { return }
        accessibilityChangePending = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            MainActor.assumeIsolated {
                self?.postAccessibilityChange()
            }
        }
    }

    private func postAccessibilityChange() {
        accessibilityChangePending = false
        NSAccessibility.post(element: self, notification: .valueChanged)
        guard let spoken = reader?.announcement()?.trimmingCharacters(in: .whitespacesAndNewlines), !spoken.isEmpty,
              NSWorkspace.shared.isVoiceOverEnabled
        else { return }
        NSAccessibility.post(
            element: NSApp as Any,
            notification: .announcementRequested,
            userInfo: [
                .announcement: String(spoken.prefix(500)),
                .priority: NSAccessibilityPriorityLevel.high.rawValue,
            ]
        )
    }
}
