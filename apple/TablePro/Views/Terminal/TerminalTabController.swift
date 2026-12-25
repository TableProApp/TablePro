import AppKit
import SwiftUI
import TableProFFI

// A terminal tab's content: the find bar, the surface in its scroller, and once the program ends, a bar under its output
// that says so and offers Reopen. A tab switch frees the controller and its reader; the session goes on without them.
@MainActor
final class TerminalTabController: NSViewController, TerminalTabSessionObserver {
    let session: TerminalTabSession
    private let surface: TerminalSurfaceView
    private let scrollView: TerminalScrollView
    private var findBar: TerminalFindBar?
    private var exitBar: NSView?
    private let stack = NSStackView()
    private let closeTitle: String
    private let onReopen: @MainActor () -> Void
    private let onClose: @MainActor () -> Void

    init(
        session: TerminalTabSession,
        closeTitle: String = String(localized: "Close Tab"),
        onReopen: @escaping @MainActor () -> Void,
        onClose: @escaping @MainActor () -> Void
    ) {
        self.session = session
        self.closeTitle = closeTitle
        self.onReopen = onReopen
        self.onClose = onClose
        surface = TerminalSurfaceView(session: session)
        scrollView = TerminalScrollView(surface: surface)
        super.init(nibName: nil, bundle: nil)
        surface.onFind = { [weak self] in
            self?.showFindBar()
        }
        surface.onRender = { [weak self] in
            self?.findBar?.refreshCount()
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override func loadView() {
        let container = NSView()
        stack.orientation = .vertical
        stack.alignment = .width
        stack.distribution = .fill
        stack.spacing = 0
        stack.translatesAutoresizingMaskIntoConstraints = false
        stack.addArrangedSubview(scrollView)
        scrollView.setContentHuggingPriority(.defaultLow, for: .vertical)
        container.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            stack.topAnchor.constraint(equalTo: container.topAnchor),
            stack.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])
        view = container
        session.observer = self
        session.finder = self
        showState()
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        surface.requestFrame()
        view.window?.makeFirstResponder(surface)
    }

    func teardown() {
        if session.observer === self {
            session.observer = nil
        }
        if session.finder === self {
            session.finder = nil
        }
        findBar?.cancel()
        surface.releaseReader()
    }

    func terminalSessionNeedsRedraw(_ session: TerminalTabSession) {
        surface.requestFrame()
    }

    func terminalSessionDidChangeState(_ session: TerminalTabSession) {
        showState()
    }

    func terminalSessionDidRing(_ session: TerminalTabSession) {
        if view.window?.isKeyWindow == true {
            NSSound.beep()
        } else {
            NSApp.requestUserAttention(.informationalRequest)
        }
    }

    private func showState() {
        exitBar?.removeFromSuperview()
        exitBar = nil
        surface.requestFrame()
        guard case .exited(let code, let signal) = session.state else {
            dropFindBar()
            // A Reopen brings a program back with no appearance callback, so it takes the keys here.
            view.window?.makeFirstResponder(surface)
            return
        }
        let bar = NSHostingView(rootView: session.opening.map(openingBar) ?? endedBar(code: code, signal: signal))
        bar.setContentHuggingPriority(.required, for: .vertical)
        stack.addArrangedSubview(bar)
        exitBar = bar
    }

    // The bar searched the program that ended; a Reopen starts a new one with nothing to find yet.
    private func dropFindBar() {
        guard let bar = findBar else { return }
        bar.cancel()
        stack.removeArrangedSubview(bar)
        bar.removeFromSuperview()
        findBar = nil
    }

    private func openingBar(_ opening: TerminalOpening) -> NoticeBar {
        let tabId = session.tabId
        return NoticeBar(
            severity: .info,
            message: opening.title,
            actions: [PaneAction(String(localized: "Cancel"), identifier: "terminal.cancelOpening") {
                TerminalSessions.shared.cancelLaunch(tabId: tabId)
            }],
            showsProgress: true
        )
    }

    private func endedBar(code: Int32?, signal: Int32?) -> NoticeBar {
        let again = session.kind.script == nil ? String(localized: "Reopen") : String(localized: "Run Again")
        return NoticeBar(
            severity: Self.exitSeverity(
                kind: session.kind, code: code, endedByItself: session.endCause == nil && signal == nil
            ),
            message: session.exitedTitle,
            detail: exitReason(code: code, signal: signal),
            actions: [
                PaneAction(again, identifier: "terminal.reopen") { [weak self] in
                    self?.onReopen()
                },
                PaneAction(closeTitle, identifier: "terminal.closeTab") { [weak self] in
                    self?.onClose()
                },
            ]
        )
    }

    // psql and others exit with 0 after a statement failed, so a clean exit is no success to show. A shell exits with
    // its last command's code, which says nothing went wrong with the shell.
    static func exitSeverity(kind: TerminalTabSession.Kind, code: Int32?, endedByItself: Bool) -> NoticeSeverity {
        guard endedByItself, let code else { return .error }
        return code == 0 || kind.client == nil ? .info : .error
    }

    private func exitReason(code: Int32?, signal: Int32?) -> String? {
        if session.endCause == .disconnect {
            return String(localized: "The connection closed.")
        }
        if session.endCause == .relayClosed {
            return String(localized: "The connection's tunnel or proxy closed.")
        }
        if session.endCause == .sshConnectionLost {
            return String(localized: "The connection to the SSH server closed.")
        }
        if let signal {
            return String(format: String(localized: "Ended by signal %lld."), Int64(signal))
        }
        return code.map { String(format: String(localized: "Exit code %lld."), Int64($0)) }
    }

    private func showFindBar() {
        shownFindBar().focus()
    }

    private func shownFindBar() -> TerminalFindBar {
        if let findBar { return findBar }
        let bar = TerminalFindBar(session: session)
        bar.onClose = { [weak self] in
            self?.hideFindBar()
        }
        bar.onChange = { [weak self] in
            self?.surface.requestFrame()
        }
        bar.setContentHuggingPriority(.required, for: .vertical)
        stack.insertArrangedSubview(bar, at: 0)
        findBar = bar
        return bar
    }

    private func hideFindBar() {
        guard let bar = findBar else { return }
        stack.removeArrangedSubview(bar)
        bar.removeFromSuperview()
        findBar = nil
        surface.requestFrame()
        view.window?.makeFirstResponder(surface)
    }
}

extension TerminalTabController: TerminalFinding {
    func showFind() {
        showFindBar()
    }

    // With the bar closed or empty, the last term is looked for again, and the search lands on the newest match by itself.
    func stepFind(older: Bool) {
        guard let findBar, !findBar.isEmpty else {
            guard !session.findTerm.isEmpty else { return }
            shownFindBar().find(session.findTerm)
            return
        }
        findBar.step(older: older)
    }

    func useSelectionForFind() {
        guard let term = session.findableSelection else { return }
        shownFindBar().find(term)
    }
}
