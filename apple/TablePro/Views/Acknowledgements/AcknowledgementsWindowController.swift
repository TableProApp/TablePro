//
//  AcknowledgementsWindowController.swift
//  TablePro
//

import AppKit
import SwiftUI

/// Hosts the open source acknowledgements. One instance is kept for the app's lifetime, the
/// same shape `SettingsWindowController` uses for the other utility window.
@MainActor
internal final class AcknowledgementsWindowController: NSWindowController {
    private static var shared: AcknowledgementsWindowController?
    private static let windowSize = NSSize(width: 820, height: 540)
    private static let minimumSize = NSSize(width: 720, height: 460)

    internal static func present() {
        let controller = shared ?? AcknowledgementsWindowController()
        shared = controller
        controller.showWindow(nil)
        controller.window?.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate()
    }

    private convenience init() {
        let inventory = ThirdPartyLicenseInventory.bundled()
        let selection = SidebarSelection<ThirdPartyComponent.ID>()
        let search = AcknowledgementsSearch()
        let split = SidebarSplitViewController(
            sidebar: AcknowledgementsSidebar(inventory: inventory, selection: selection, search: search),
            detail: AcknowledgementsDetail(inventory: inventory, selection: selection, search: search),
            sidebarThickness: 220...340,
            idealSidebarThickness: 260,
            detailMinimumThickness: 500
        )

        let window = SecondaryWindowShell.makeWindow(
            identifier: WindowIdentifier.acknowledgements,
            size: Self.windowSize,
            minSize: Self.minimumSize
        )
        window.title = String(localized: "Acknowledgements")
        window.isRestorable = false
        window.contentViewController = split
        window.setContentSize(Self.windowSize)
        window.applyAutosaveName(WindowIdentifier.acknowledgements)
        self.init(window: window)
    }
}
