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
        let window = NSWindow.titled(String(localized: "What's New"), contentViewController: hosting)
        close = { [weak window] in window?.performClose(nil) }
        // The setup guide's style, except that its background doesn't move the window: a drag here selects text.
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
        // The title stays set: the Window menu and VoiceOver read it.
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.isRestorable = false
        window.setContentSize(NSSize(width: 480, height: 520))
        window.center()
        self.init(window: window)
    }
}
