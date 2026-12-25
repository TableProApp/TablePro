import AppKit
import SwiftUI

// The shell in the unavailable pane's place: what is wrong with the connection stays on top with its fix, and the
// terminal takes the rest.
struct ServerShellPane: View {
    @ObservedObject var shell: ServerShell
    let headline: String
    let severity: NoticeSeverity
    let recovery: [PaneAction]

    var body: some View {
        VStack(spacing: 0) {
            NoticeBar(
                severity: severity,
                message: headline,
                actions: recovery + [
                    PaneAction(String(localized: "Close Shell"), identifier: "server-shell-close") {
                        Task { await shell.closeByUser() }
                    },
                ]
            )
            if let session = shell.session {
                ServerShellTerminal(session: session, onReopen: { shell.reopen() }, onClose: { shell.close() })
                    .id(session.tabId)
            } else {
                StatePane(.loading(PaneState.Loading(
                    title: TerminalOpening.sshShellTitle,
                    cancel: PaneAction(String(localized: "Cancel"), identifier: "terminal.cancelOpening") {
                        shell.cancelOpening()
                    }
                )))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private struct ServerShellTerminal: NSViewControllerRepresentable {
    let session: TerminalTabSession
    let onReopen: @MainActor () -> Void
    let onClose: @MainActor () -> Void

    func makeNSViewController(context: Context) -> TerminalTabController {
        TerminalTabController(
            session: session, closeTitle: String(localized: "Close Shell"), onReopen: onReopen, onClose: onClose
        )
    }

    func updateNSViewController(_ controller: TerminalTabController, context: Context) {}

    static func dismantleNSViewController(_ controller: TerminalTabController, coordinator: ()) {
        controller.teardown()
    }
}
