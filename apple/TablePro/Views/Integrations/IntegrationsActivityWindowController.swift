//
//  IntegrationsActivityWindowController.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class IntegrationsActivityWindowController: NSWindowController {
    private static var shared: IntegrationsActivityWindowController?

    internal static func present() {
        let controller = shared ?? IntegrationsActivityWindowController()
        shared = controller
        controller.showWindow(nil)
        controller.window?.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate()
    }

    private convenience init() {
        let hosting = NSHostingController(rootView: IntegrationsActivityContent().environment(\.appServices, .live))
        hosting.sizingOptions = []
        // The panes' toolbar items, search and subtitle reach the window through scene bridging (macOS 14).
        if #available(macOS 14.0, *) {
            hosting.sceneBridgingOptions = [.toolbars, .title]
        }
        let window = SecondaryWindowShell.makeWindow(
            identifier: WindowIdentifier.integrationsActivity,
            size: NSSize(width: 960, height: 600),
            minSize: NSSize(width: 720, height: 400)
        )
        window.title = String(localized: "MCP Activity")
        window.contentViewController = hosting
        window.setContentSize(NSSize(width: 960, height: 600))
        if let autosaveName = SplitViewAutosaveName.current(WindowIdentifier.integrationsActivity) {
            window.setFrameAutosaveName(autosaveName)
        }
        self.init(window: window)
    }
}
