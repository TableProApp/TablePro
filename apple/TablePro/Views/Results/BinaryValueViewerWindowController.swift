//
//  BinaryValueViewerWindowController.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class BinaryValueViewerWindowController: ValueViewerWindowController {
    // The views a decoded value offers appear only once it decodes, so the switcher stays over the content.
    @discardableResult
    static func open(
        data: Data,
        format: BinaryValueFormat,
        columnName: String?,
        subtitle: String? = nil,
        ordersFront: Bool = true
    ) -> NSWindow {
        let controller = BinaryValueViewerWindowController()
        return controller.present(
            identifier: "binary-value-viewer",
            title: columnName ?? format.displayName,
            subtitle: subtitle,
            autosaveName: "BinaryValueViewerWindow",
            ordersFront: ordersFront
        ) { _ in
            BinaryValueViewerView(data: data, format: format)
        }
    }
}
