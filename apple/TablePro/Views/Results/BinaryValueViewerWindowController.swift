//
//  BinaryValueViewerWindowController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

@MainActor
internal final class BinaryValueViewerWindowController: ValueViewerWindowController {
    // Tree, Text and Hex are dimmed until the value decodes; one that does not shows its bytes alone.
    @discardableResult
    static func open(
        data: Data,
        format: BinaryValueFormat,
        columnName: String?,
        subtitle: String? = nil,
        ordersFront: Bool = true
    ) -> NSWindow {
        let switcher = BinaryValueViewerView.WindowSwitcher(
            modes: CurrentValueSubject(0),
            isDecoded: CurrentValueSubject(false)
        )
        let toolbar = modeToolbar(
            identifier: "binary-value-viewer",
            titles: BinaryValueViewerView.modeTitles,
            selection: switcher.modes
        )
        toolbar.enableCommands(while: switcher.isDecoded)
        let controller = BinaryValueViewerWindowController()
        return controller.present(
            identifier: "binary-value-viewer",
            title: columnName ?? format.displayName,
            subtitle: subtitle,
            autosaveName: "BinaryValueViewerWindow",
            toolbar: toolbar,
            ordersFront: ordersFront
        ) { _ in
            BinaryValueViewerView(data: data, format: format, windowSwitcher: switcher)
        }
    }
}
