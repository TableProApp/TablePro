import SwiftUI

// Table Health's own controls in the tool's pane bar; the scope and Refresh are the scaffold's.
struct TableHealthPaneControls: View {
    @ObservedObject var viewModel: TableHealthViewModel
    let databaseType: DatabaseType
    let actions: TableHealthActions

    var body: some View {
        if viewModel.report != nil, let error = viewModel.loadError {
            warning(String(format: String(localized: "Couldn't refresh. %@"), RevealedText(error).plainText))
        }
        if let error = viewModel.storeError {
            warning(String(format: String(localized: "Could not update the finding history. %@"), error))
        }
        NativeSearchField(
            text: $viewModel.filterText,
            placeholder: String(localized: "Filter"),
            controlSize: .small,
            accessibilityIdentifier: "table-health-filter"
        )
        .frame(minWidth: 120, idealWidth: 180, maxWidth: 180)
        Toggle(String(localized: "Show Ignored"), isOn: $viewModel.showIgnored)
            .toggleStyle(.checkbox)
        Button(String(localized: "Export…")) { actions.export() }
            .disabled(!viewModel.hasExportableRows)
        Button(String(localized: "Save Fix Script…")) {
            if let script = viewModel.fixScript(for: viewModel.shownFindings, databaseType: databaseType) {
                actions.saveFixScript(script)
            }
        }
        .disabled(!viewModel.shownFindings.contains(where: TableHealthViewModel.hasFix))
    }

    private func warning(_ message: String) -> some View {
        Image(systemName: NoticeSeverity.warning.symbolName)
            .foregroundStyle(.secondary)
            .help(message)
            .accessibilityLabel(message)
    }
}
