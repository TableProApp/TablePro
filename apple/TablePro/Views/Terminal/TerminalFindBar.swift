import AppKit
import TableProFFI

// Find over the core's search, which follows the live screens and the scrollback; the frame marks the matches and the
// count follows each frame. Styled as the system's find bar: a search field, the match count, previous and next, and
// Done.
@MainActor
final class TerminalFindBar: NSView, NSSearchFieldDelegate {
    private let session: TerminalTabSession
    private let field = NSSearchField()
    private let count = NSTextField(labelWithString: "")
    private let steps = NSSegmentedControl()
    private let done = NSButton()
    private var search: Task<Void, Never>?
    // A search holds the terminal until it ends, so the count is read only once none is under way.
    private var searchesRunning = 0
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
        startSearch(for: field.stringValue)
    }

    var isEmpty: Bool {
        field.stringValue.isEmpty
    }

    func find(_ term: String) {
        field.stringValue = term
        startSearch(for: term)
    }

    private func startSearch(for needle: String) {
        session.findTerm = needle
        // The core's search runs to its end once started, so each one waits for the last; a cancel only drops its
        // answer, and the newest search, or the clear, is applied last.
        let previous = search
        previous?.cancel()
        searchesRunning += 1
        guard !needle.isEmpty else {
            search = Task { [weak self] in
                await previous?.value
                guard let self else { return }
                defer { self.searchesRunning -= 1 }
                self.session.core.clearSearch()
                self.count.stringValue = ""
                self.onChange?()
            }
            return
        }
        search = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            defer { self.searchesRunning -= 1 }
            guard !Task.isCancelled else { return }
            let state = try? await self.session.core.search(needle: needle)
            guard !Task.isCancelled else { return }
            self.show(state)
            if let match = try? self.session.core.searchStep(older: true) {
                self.show(match)
            }
            self.onChange?()
        }
    }

    // After each frame: output adds matches and a trimmed scrollback drops them, with no step to say so. A search a
    // resize restarted reads the scrollback a part per call, so the next frame asks again until it has caught up.
    func refreshCount() {
        guard searchesRunning == 0, !field.stringValue.isEmpty else { return }
        let state = session.core.searchState()
        show(state)
        if state.pending {
            onChange?()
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

    // A search holds the terminal until it ends, so a step asked meanwhile waits for it off this thread.
    func step(older: Bool) {
        guard !field.stringValue.isEmpty else { return }
        guard searchesRunning > 0 else {
            stepNow(older: older)
            return
        }
        let previous = search
        searchesRunning += 1
        search = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            defer { self.searchesRunning -= 1 }
            guard !Task.isCancelled else { return }
            self.stepNow(older: older)
        }
    }

    private func stepNow(older: Bool) {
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
        let pending = search
        pending?.cancel()
        search = nil
        session.core.clearSearch()
        guard let pending else { return }
        let core = session.core
        Task {
            await pending.value
            core.clearSearch()
        }
    }

    private func show(_ state: TerminalSearchState?) {
        count.stringValue = state.map(Self.countText) ?? ""
    }

    private func show(_ match: TerminalSearchMatch?) {
        guard let match else { return }
        show(TerminalSearchState(total: match.total, selected: match.index))
    }

    // Matches count from the newest, the one nearest the bottom; the bar counts from the top as a reader does. No match
    // yet in a scrollback still being read says nothing.
    nonisolated static func countText(_ state: TerminalSearchState) -> String {
        guard state.total > 0 else { return state.pending ? "" : String(localized: "Not found") }
        guard let selected = state.selected, selected < state.total else {
            return state.total == 1
                ? String(localized: "1 match")
                : String.localizedStringWithFormat(String(localized: "%lld matches"), Int64(clamping: state.total))
        }
        return String(format: String(localized: "%1$lld of %2$lld"), Int64(clamping: state.total - selected), Int64(clamping: state.total))
    }
}
