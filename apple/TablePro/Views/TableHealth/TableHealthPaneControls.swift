import SwiftUI

// Table Health's own controls in the tool's pane bar; the scope and Refresh are the scaffold's.
struct TableHealthPaneControls: View {
    @ObservedObject var viewModel: TableHealthViewModel
    let databaseType: DatabaseType
    let actions: TableHealthActions

    var body: some View {
        NativeSearchField(
            text: $viewModel.filterText,
            placeholder: String(localized: "Filter"),
            controlSize: .small,
            accessibilityIdentifier: "table-health-filter"
        )
        .frame(minWidth: 120, idealWidth: 180, maxWidth: 180)
        Toggle(String(localized: "Show Ignored"), isOn: $viewModel.showIgnored)
            .toggleStyle(.checkbox)
        if viewModel.scope == .resolved {
            Button(String(localized: "Clear Resolved")) { viewModel.clearResolved() }
                .disabled(viewModel.resolvedCount == 0)
                .accessibilityIdentifier("table-health-clear-resolved")
        }
        Button(String(localized: "Export…")) { actions.export() }
            .disabled(!viewModel.hasExportableRows)
        Button(String(localized: "Save Fix Script…")) {
            if let script = viewModel.fixScript(for: viewModel.shownFindings, databaseType: databaseType) {
                actions.saveFixScript(script)
            }
        }
        .disabled(!viewModel.shownFindings.contains(where: TableHealthViewModel.hasFix))
    }
}
