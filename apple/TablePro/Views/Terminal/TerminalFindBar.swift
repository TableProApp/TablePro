import AppKit
import TableProFFI

// Find over the core's search, which follows the live screens and the scrollback; the frame marks the matches. Styled as
// the system's find bar: a search field, the match count, previous and next, and Done.
@MainActor
final class TerminalFindBar: NSView, NSSearchFieldDelegate {
    private let session: TerminalTabSession
    private let field = NSSearchField()
    private let count = NSTextField(labelWithString: "")
    private let steps = NSSegmentedControl()
    private let done = NSButton()
    private var search: Task<Void, Never>?
    var onClose: (() -> Void)?
    var onChange: (() -> Void)?

    init(session: TerminalTabSession) {
        self.session = session
        super.init(frame: .zero)
        field.placeholderString = String(localized: "Find")
        field.delegate = self
        field.sendsSearchStringImmediately = true
        field.setAccessibilityIdentifier("terminal.find.field")
        count.textColor = .secondaryLabelColor
        count.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        steps.segmentCount = 2
        steps.trackingMode = .momentary
        steps.setImage(NSImage(systemSymbolName: "chevron.up", accessibilityDescription: String(localized: "Previous")), forSegment: 0)
        steps.setImage(NSImage(systemSymbolName: "chevron.down", accessibilityDescription: String(localized: "Next")), forSegment: 1)
        steps.target = self
        steps.action = #selector(stepped(_:))
        done.title = String(localized: "Done")
        done.bezelStyle = .push
        done.controlSize = .small
        done.target = self
        done.action = #selector(close)
        let stack = NSStackView(views: [field, count, steps, done])
        stack.orientation = .horizontal
        stack.spacing = 8
        stack.edgeInsets = NSEdgeInsets(top: 6, left: 10, bottom: 6, right: 10)
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor),
            field.widthAnchor.constraint(greaterThanOrEqualToConstant: 180),
        ])
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    func focus() {
        window?.makeFirstResponder(field)
        field.selectText(nil)
    }

    func controlTextDidChange(_ notification: Notification) {
        let needle = field.stringValue
        search?.cancel()
        guard !needle.isEmpty else {
            session.core.clearSearch()
            count.stringValue = ""
            onChange?()
            return
        }
        search = Task { [weak self] in
            guard let self else { return }
            let state = try? await self.session.core.search(needle: needle)
            guard !Task.isCancelled else { return }
            self.show(state)
            if let match = try? self.session.core.searchStep(older: true) {
                self.show(match)
            }
            self.onChange?()
        }
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        switch selector {
        case #selector(NSResponder.insertNewline(_:)):
            step(older: !NSEvent.modifierFlags.contains(.shift))
            return true
        case #selector(NSResponder.cancelOperation(_:)):
            close()
            return true
        default:
            return false
        }
    }

    @objc private func stepped(_ sender: NSSegmentedControl) {
        step(older: sender.selectedSegment == 0)
    }

    private func step(older: Bool) {
        guard !field.stringValue.isEmpty else { return }
        if let match = try? session.core.searchStep(older: older) {
            show(match)
        }
        onChange?()
    }

    @objc func close() {
        cancel()
        onClose?()
    }

    // The search lives in the session, which outlives the bar.
    func cancel() {
        search?.cancel()
        search = nil
        session.core.clearSearch()
    }

    private func show(_ state: TerminalSearchState?) {
        guard let state else {
            count.stringValue = ""
            return
        }
        count.stringValue = state.total == 0
            ? String(localized: "Not found")
            : String(format: String(localized: "%lld matches"), Int64(state.total))
    }

    // Matches count from the newest, the one nearest the bottom; the bar counts from the top as a reader does.
    private func show(_ match: TerminalSearchMatch?) {
        guard let match else { return }
        count.stringValue = String(
            format: String(localized: "%1$lld of %2$lld"),
            Int64(match.total - match.index),
            Int64(match.total)
        )
    }
}
