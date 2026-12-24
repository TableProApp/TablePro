//
//  ResultComparisonWindowController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

@MainActor
internal final class ResultComparisonWindowController: ValueViewerWindowController {
    private var modelObserver: AnyCancellable?

    @discardableResult
    static func open(model: ResultComparisonModel) -> ResultComparisonWindowController {
        let controller = ResultComparisonWindowController()
        let toolbar = ResultComparisonToolbar.make(model: model)
        let window = controller.present(
            identifier: "result-comparison",
            title: String(localized: "Compare Results"),
            subtitle: model.subtitle,
            autosaveName: "ResultComparisonWindow",
            size: NSSize(width: 960, height: 600),
            toolbar: toolbar
        ) { _ in
            ResultComparisonView(model: model)
        }
        // The model announces a change before it makes it, so the window reads it on the next turn.
        controller.modelObserver = model.objectWillChange
            .receive(on: DispatchQueue.main)
            .sink { [weak window, weak toolbar, weak model] _ in
                guard let window, let toolbar, let model else { return }
                window.subtitle = model.subtitle
                toolbar.refresh()
            }
        return controller
    }
}
