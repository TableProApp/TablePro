import AppKit
import SwiftUI

@MainActor
internal final class WhatsNewWindowController: NSWindowController {
    private static var shared: WhatsNewWindowController?

    internal static func present() {
        let controller = shared ?? WhatsNewWindowController()
        shared = controller
        controller.showWindow(nil)
        controller.window?.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate()
    }

    internal convenience init() {
        var close: () -> Void = {}
        let content = WhatsNewView(
            onViewFullChangelog: {
                guard let url = URL(string: MainMenuLink.changelog) else { return }
                NSWorkspace.shared.open(url)
            },
            onDone: { close() }
        )
        let hosting = NSHostingController(rootView: content)
        let window = NSWindow(contentViewController: hosting)
        close = { [weak window] in window?.performClose(nil) }
        window.title = String(localized: "What's New")
        window.titleVisibility = .hidden
        window.keepsKeyViewLoopCurrent()
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable]
        window.isRestorable = false
        window.setContentSize(NSSize(width: 480, height: 380))
        window.center()
        self.init(window: window)
    }
}
