//
//  DataGridEmptyStateView.swift
//  TablePro
//

import AppKit
import SwiftUI

// What the empty state offers, resolved apart from the view so the wording and the actions are testable.
@MainActor
enum DataGridEmptyStatePane {
    struct Actions {
        var addRow: (@MainActor () -> Void)?
        var importData: @MainActor () -> Void = {}
        var clearFilter: @MainActor () -> Void = {}
        var editFilter: @MainActor () -> Void = {}
    }

    static func paneState(for state: DataGridEmptyState, actions: Actions) -> PaneState {
        switch state.kind {
        case .noRows:
            return .empty(PaneState.Empty(
                title: String(localized: "No Rows"),
                message: String(format: String(localized: "%@ has no rows."), state.subject),
                systemImage: "tablecells",
                primary: actions.addRow.map {
                    PaneAction(String(localized: "Add Row"), identifier: "grid-empty-add-row", perform: $0)
                },
                secondary: state.offersImport
                    ? [PaneAction(String(localized: "Import Data…"), identifier: "grid-empty-import", perform: actions.importData)]
                    : []
            ))
        case .noMatchingRows:
            return .filteredEmpty(
                subject: state.subject,
                clear: actions.clearFilter,
                edit: state.offersEditFilter ? actions.editFilter : nil
            )
        }
    }
}

// Lies over the grid's body below its header, so the column names stay in view as a list's empty state does.
// A right-click on it opens the grid's own empty-space menu.
@MainActor
final class DataGridEmptyStateView: NSView {
    private let host: NSHostingView<StatePane>
    var emptySpaceMenu: (() -> NSMenu?)?

    init(state: PaneState) {
        host = NSHostingView(rootView: StatePane(state))
        host.sizingOptions = []
        super.init(frame: .zero)
        host.autoresizingMask = [.width, .height]
        addSubview(host)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func show(_ state: PaneState) {
        host.rootView = StatePane(state)
    }

    override func layout() {
        super.layout()
        host.frame = bounds
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        emptySpaceMenu?()
    }
}
