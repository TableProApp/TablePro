import AppKit
import SwiftUI

// `TextField` clips instead of scrolling, and `TextEditor` keeps substitutions that would rewrite a stored value.
internal struct TextValueEditor: NSViewRepresentable {
    internal enum Style {
        // The system text colors.
        case plain
        // The editor's colors while the active theme sets them.
        case code
    }

    @Binding var text: String
    var isEditable: Bool = true
    var font: NSFont
    var borderType: NSBorderType = .noBorder
    var movesFocusOnTab: Bool = false
    var textContainerInset = NSSize(width: 4, height: 6)
    var style: Style = .plain
    var marksInvisibleCharacters = false
    // nil leaves the scroll and text views as AppKit made them; the other callers rely on that.
    var drawsBackground: Bool?
    // A new one is another document: the view shows it from the top, with no undo left from the one before.
    var documentID: AnyHashable?
    var accessibilityLabel: String?

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSTextView.scrollableTextView()
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true

        guard let textView = scrollView.documentView as? NSTextView else { return scrollView }
        TextValueEditor.applyPlainTextDefaults(to: textView)
        textView.delegate = context.coordinator
        applyConfiguration(to: scrollView, textView: textView, coordinator: context.coordinator)

        textView.string = text
        context.coordinator.lastAppliedText = text
        context.coordinator.documentID = documentID
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = scrollView.documentView as? NSTextView else { return }
        applyConfiguration(to: scrollView, textView: textView, coordinator: context.coordinator)

        if context.coordinator.documentID != documentID {
            context.coordinator.documentID = documentID
            openDocument(in: textView, coordinator: context.coordinator)
            return
        }
        guard context.coordinator.lastAppliedText != text else { return }
        context.coordinator.lastAppliedText = text

        let caret = textView.selectedRange().location
        textView.string = text
        let clamped = min(caret, (text as NSString).length)
        textView.setSelectedRange(NSRange(location: clamped, length: 0))
    }

    // The typing undo indexes into the text being replaced, and undoing it afterwards raises (measured). NSTextView files
    // it under its text storage, so only this view's history goes.
    private func openDocument(in textView: NSTextView, coordinator: Coordinator) {
        textView.breakUndoCoalescing()
        if let storage = textView.textStorage {
            textView.undoManager?.removeAllActions(withTarget: storage)
        }
        if coordinator.lastAppliedText != text {
            coordinator.lastAppliedText = text
            textView.string = text
        }
        textView.setSelectedRange(NSRange(location: 0, length: 0))
        textView.scroll(.zero)
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(text: $text, movesFocusOnTab: movesFocusOnTab)
    }

    static func applyPlainTextDefaults(to textView: NSTextView) {
        disableSubstitutions(in: textView)
        textView.usesFindBar = true
        textView.isIncrementalSearchingEnabled = true
        textView.allowsUndo = true
    }

    // A stored value reaches the database as typed, so every substitution is off, the shared field editor's too.
    static func disableSubstitutions(in textView: NSTextView) {
        textView.isRichText = false
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.isAutomaticLinkDetectionEnabled = false
        textView.isAutomaticDataDetectionEnabled = false
    }

    private func applyConfiguration(to scrollView: NSScrollView, textView: NSTextView, coordinator: Coordinator) {
        coordinator.text = $text
        coordinator.movesFocusOnTab = movesFocusOnTab
        if scrollView.borderType != borderType {
            scrollView.borderType = borderType
        }
        if let drawsBackground {
            if scrollView.drawsBackground != drawsBackground {
                scrollView.drawsBackground = drawsBackground
            }
            if textView.drawsBackground != drawsBackground {
                textView.drawsBackground = drawsBackground
            }
        }
        if textView.font != font {
            textView.font = font
        }
        if textView.textContainerInset != textContainerInset {
            textView.textContainerInset = textContainerInset
        }
        if textView.isEditable != isEditable {
            textView.isEditable = isEditable
        }
        // A SwiftUI label would land on the scroll view, and VoiceOver reads the text view.
        if let accessibilityLabel, textView.accessibilityLabel() != accessibilityLabel {
            textView.setAccessibilityLabel(accessibilityLabel)
        }
        if !textView.isSelectable {
            textView.isSelectable = true
        }
        applyStyle(to: textView, coordinator: coordinator)
        applyInvisibleCharacterMarks(to: textView, coordinator: coordinator)
    }

    private func applyInvisibleCharacterMarks(to textView: NSTextView, coordinator: Coordinator) {
        if let display = coordinator.invisibleCharacters {
            display.isEnabled = marksInvisibleCharacters
        } else if marksInvisibleCharacters {
            coordinator.invisibleCharacters = InvisibleCharacterTextDisplay.install(on: textView, isEnabled: true)
        }
    }

    private func applyStyle(to textView: NSTextView, coordinator: Coordinator) {
        switch style {
        case .plain:
            coordinator.themeStyle?.detach()
            coordinator.themeStyle = nil
        case .code:
            guard coordinator.themeStyle == nil else { return }
            coordinator.themeStyle = ThemeTextViewStyle(textView: textView)
        }
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var text: Binding<String>
        var movesFocusOnTab: Bool
        // Skips bridging the whole NSString back on every update pass, 45 ms on a 1 MB value.
        var lastAppliedText: String = ""
        var documentID: AnyHashable?
        var themeStyle: ThemeTextViewStyle?
        var invisibleCharacters: InvisibleCharacterTextDisplay?

        init(text: Binding<String>, movesFocusOnTab: Bool) {
            self.text = text
            self.movesFocusOnTab = movesFocusOnTab
        }

        func textDidChange(_ notification: Notification) {
            guard let textView = notification.object as? NSTextView else { return }
            let value = textView.string
            lastAppliedText = value
            text.wrappedValue = value
        }

        func textView(_ textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
            guard movesFocusOnTab else { return false }
            if commandSelector == #selector(NSResponder.insertTab(_:)) {
                textView.window?.selectNextKeyView(nil)
                return true
            }
            if commandSelector == #selector(NSResponder.insertBacktab(_:)) {
                textView.window?.selectPreviousKeyView(nil)
                return true
            }
            return false
        }
    }
}
