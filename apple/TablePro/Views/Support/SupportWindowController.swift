//
//  SupportWindowController.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProFFI

// Sized by its view and never resizable, so it saves no frame: a saved one would clip a longer translation for good.
@MainActor
internal final class SupportWindowController: NSWindowController {
    private static var shared: SupportWindowController?

    // One window serves every entry, so each opening hands it the referrer its purchase link reports.
    internal static func present(from referrer: SupportReferrerArg) {
        let controller = shared ?? SupportWindowController(referrer: referrer)
        shared = controller
        (controller.window?.contentViewController as? NSHostingController<SupportView>)?.rootView =
            SupportView(referrer: referrer)
        controller.showWindow(nil)
        controller.window?.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate()
    }

    // The menu item and the links that open it (D-08: one name per idea).
    internal static let windowTitle = String(localized: "Support TablePro")

    private convenience init(referrer: SupportReferrerArg) {
        let hosting = NSHostingController(rootView: SupportView(referrer: referrer))
        hosting.sizingOptions = [.preferredContentSize]

        let window = NSWindow.titled(Self.windowTitle, contentViewController: hosting)
        window.identifier = NSUserInterfaceItemIdentifier(WindowIdentifier.support)
        window.styleMask = [.titled, .closable]
        window.isRestorable = false
        window.center()
        self.init(window: window)
    }
}
