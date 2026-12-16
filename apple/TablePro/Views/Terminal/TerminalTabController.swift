import AppKit
import SwiftUI
import TableProFFI

// A terminal tab's content: the find bar, the surface in its scroller, and once the program ends, a pane that says so
// and offers Reopen. A tab switch frees the controller and its reader; the session goes on without them.
@MainActor
final class TerminalTabController: NSViewController, TerminalTabSessionObserver {
    let session: TerminalTabSession
    private let surface: TerminalSurfaceView
    private let scrollView: TerminalScrollView
    private var findBar: TerminalFindBar?
    private var exitPane: NSView?
    private let stack = NSStackView()
    private let onReopen: @MainActor () -> Void
    private let onClose: @MainActor () -> Void

    init(session: TerminalTabSession, onReopen: @escaping @MainActor () -> Void, onClose: @escaping @MainActor () -> Void) {
        self.session = session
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
        showState()
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        // A program that ended while another tab showed has its last line read only once the surface can fetch.
        if !session.isRunning {
            showState()
        }
        surface.requestFrame()
        if session.isRunning {
            view.window?.makeFirstResponder(surface)
        }
    }

    func teardown() {
        if session.observer === self {
            session.observer = nil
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
        exitPane?.removeFromSuperview()
        exitPane = nil
        guard case .exited(let code, let signal) = session.state else {
            scrollView.isHidden = false
            surface.requestFrame()
            // A Reopen brings the surface back with no appearance callback, so it takes the keys here.
            if findBar == nil, let window = view.window {
                window.makeFirstResponder(surface)
            }
            return
        }
        // The bar searched the program that ended; a Reopen starts a new one with nothing to find yet.
        if let bar = findBar {
            bar.cancel()
            stack.removeArrangedSubview(bar)
            bar.removeFromSuperview()
            findBar = nil
        }
        // The program's last words are at the bottom, wherever the user had scrolled.
        try? session.core.scroll(target: .bottom)
        surface.render()
        let pane = NSHostingView(rootView: StatePane(.empty(PaneState.Empty(
            title: session.exitedTitle,
            message: exitMessage(code: code, signal: signal),
            systemImage: "terminal",
            primary: PaneAction(String(localized: "Reopen"), identifier: "terminal.reopen") { [weak self] in
                self?.onReopen()
            },
            secondary: [PaneAction(String(localized: "Close Tab"), identifier: "terminal.closeTab") { [weak self] in
                self?.onClose()
            }]
        ))))
        pane.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(pane)
        NSLayoutConstraint.activate([
            pane.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            pane.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            pane.topAnchor.constraint(equalTo: view.topAnchor),
            pane.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        scrollView.isHidden = true
        exitPane = pane
    }

    private func exitMessage(code: Int32?, signal: Int32?) -> String {
        var lines: [String] = []
        if session.endCause == .disconnect {
            lines.append(String(localized: "The connection closed."))
        } else if session.endCause == .relayClosed {
            lines.append(String(localized: "The connection's tunnel or proxy closed."))
        } else if session.endCause == .sshConnectionLost {
            lines.append(String(localized: "The connection to the SSH server closed."))
        } else if let signal {
            lines.append(String(format: String(localized: "Ended by signal %lld."), Int64(signal)))
        } else if let code {
            lines.append(String(format: String(localized: "Exit code %lld."), Int64(code)))
        }
        let last = surface.reader?.textModel.string
            .split(separator: "\n", omittingEmptySubsequences: true)
            .last { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        if let last {
            lines.append(String(last).trimmingCharacters(in: .whitespaces))
        }
        return lines.joined(separator: "\n")
    }

    private func showFindBar() {
        if let findBar {
            findBar.focus()
            return
        }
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
        bar.focus()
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
