//
//  DataGridModelReader.swift
//  TablePro
//

import SwiftUI

// Re-renders its content when the model's selection or display order moves, for views outside the grid.
struct DataGridModelReader<Content: View>: View {
    @ObservedObject var model: DataGridModel
    @ViewBuilder let content: (DataGridModel) -> Content

    var body: some View {
        content(model)
    }
}

// The status bar's only live-model inputs are the selected-row count and the displayed-row count. It observes those
// two revisions instead of the whole model (`@ObservedObject`), so an editability or fitting-height publish, which it
// does not show, no longer rebuilds it. Keyed on both revisions, not the count alone, so the displayed-row count still
// refreshes when a registry switch or a stale-schema redraw moves it with the selection unchanged.
struct StatusBarModelReader<Content: View>: View {
    let model: DataGridModel
    let content: (Int) -> Content
    @State private var revisions = DataGridStatusCountRevision(selection: .min, display: .min)

    init(model: DataGridModel, @ViewBuilder content: @escaping (Int) -> Content) {
        self.model = model
        self.content = content
    }

    var body: some View {
        // Passing `revisions` ties body to it, so a selection or display bump re-renders and both the selected-row
        // count here and the displayed-row count the status bar reads come out fresh.
        content(selectedRowCount(at: revisions))
            .onReceive(model.statusCountRevisions) { revisions = $0 }
    }

    // `revisions` is read only to establish the dependency; the count is the model's live value.
    private func selectedRowCount(at _: DataGridStatusCountRevision) -> Int {
        model.selection.affectedRows.count
    }
}

// Runs `onChange` for every selection change of the model, and once when it starts watching another one.
struct GridSelectionWatcher: View {
    @ObservedObject var model: DataGridModel
    let onAttach: () -> Void
    let onChange: (_ rowsChanged: Bool) -> Void
    @State private var selectedRowRuns = RowIDRuns()

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
            .onAppear {
                selectedRowRuns = model.selectedRowRuns
                onAttach()
            }
            .onChange(of: model.selectionRevision) { _ in
                let runs = model.selectedRowRuns
                let rowsChanged = runs != selectedRowRuns
                selectedRowRuns = runs
                onChange(rowsChanged)
            }
    }
}
