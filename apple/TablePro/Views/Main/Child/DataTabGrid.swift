//
//  DataTabGrid.swift
//  TablePro
//

import SwiftUI

// The data tab's grid. No `.id`: one DataGridViewController is reused across tabs, moved to the new tab's model by
// DataGridRepresentable.updateNSViewController -> adopt(_:). onChange is handed the presentation that names its tab, so
// it writes the incoming tab's configuration, and it claims focus through the coordinator's current grid, since onAppear
// fires only on the first mount.
struct DataTabGrid: View {
    let coordinator: MainContentCoordinator
    let model: DataGridModel
    let presentation: DataTabGridPresentation

    var body: some View {
        DataGridView(model: model)
            .frame(maxHeight: .infinity, alignment: .top)
            .onAppear {
                coordinator.applyGridPresentation(presentation)
                focusIfRequested()
            }
            .onChange(of: presentation) {
                coordinator.applyGridPresentation($0)
                focusIfRequested()
            }
    }

    // An explicit open asks for the keyboard once the grid is in its window. onChange runs the previous body's closure,
    // so `self.model` is the outgoing tab's; focus the coordinator's current grid, resolved when the task runs.
    private func focusIfRequested() {
        guard coordinator.consumePendingGridFocus() else { return }
        let coordinator = coordinator
        Task { @MainActor in
            coordinator.focusActiveGrid()
        }
    }
}
