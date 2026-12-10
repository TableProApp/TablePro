//
//  PhpViewerWindowController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

@MainActor
internal final class PhpViewerWindowController: ValueViewerWindowController {
    @discardableResult
    static func open(text: String?, columnName: String?, subtitle: String? = nil, ordersFront: Bool = true) -> NSWindow {
        let modes = CurrentValueSubject<Int, Never>(0)
        let controller = PhpViewerWindowController()
        return controller.present(
            identifier: "php-viewer",
            title: columnName ?? String(localized: "PHP"),
            subtitle: subtitle,
            autosaveName: "PhpViewerWindow",
            toolbar: modeToolbar(identifier: "php-viewer", titles: PhpViewerView.modeTitles, selection: modes),
            ordersFront: ordersFront
        ) { _ in
            PhpViewerView(rawValue: text ?? "", chrome: .window(modes: modes))
        }
    }
}
