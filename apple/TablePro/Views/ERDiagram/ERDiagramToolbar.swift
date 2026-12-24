import SwiftUI

// The diagram's floating group: zoom, Reset Layout, Export, and one menu with the selection's commands, the display
// options and the rarer commands. Refresh is also the toolbar's and the canvas menu's; Discard is the pending changes bar's.
struct ERDiagramToolbar: View {
    @ObservedObject var viewModel: ERDiagramViewModel
    @ObservedObject var viewport: DiagramViewportController
    let onExport: (ERDiagramExportFormat) -> Void
    let onCopyMermaid: () -> Void
    var onBuildJoinQuery: (() -> Void)?

    var body: some View {
        DiagramZoomToolbar(viewport: viewport) {
            Divider().frame(height: 16)

            Button {
                viewModel.resetLayout()
            } label: {
                Label(String(localized: "Reset Layout"), systemImage: "arrow.counterclockwise")
                    .labelStyle(.iconControl)
            }
            .help(String(localized: "Reset Layout"))
            .accessibilityIdentifier("er-diagram-reset-layout")

            exportMenu
            optionsMenu
        }
        .padding(12)
    }

    // Only `.contain` names an icon-only menu without hiding its items.
    private var exportMenu: some View {
        Menu {
            ForEach(ERDiagramExportFormat.allCases) { format in
                Button {
                    onExport(format)
                } label: {
                    Text(verbatim: "\(format.name)\u{2026}")
                }
            }
            Divider()
            Button(String(localized: "Copy as Mermaid"), action: onCopyMermaid)
        } label: {
            Label(String(localized: "Export"), systemImage: "square.and.arrow.up")
                .labelStyle(.iconOnly)
        }
        .menuIndicator(.hidden)
        .fixedSize()
        .help(String(localized: "Export"))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(localized: "Export"))
        .accessibilityIdentifier("er-diagram-export")
    }

    private var selectionItems: some View {
        ForEach(Array(viewModel.selectionMenuSections.filter { !$0.isEmpty }.enumerated()), id: \.offset) { _, section in
            ForEach(section, id: \.title) { entry in
                Button(entry.title) { viewModel.perform(entry.command) }
            }
            Divider()
        }
    }

    private var optionsMenu: some View {
        Menu {
            selectionItems
            Toggle(String(localized: "Compact Mode"), isOn: $viewModel.isCompactMode)
            Toggle(String(localized: "Connect to Columns"), isOn: $viewModel.connectsColumns)
                .accessibilityIdentifier("er-diagram-connect-columns")
            Toggle(String(localized: "Show Views"), isOn: $viewModel.showsViews)
                .accessibilityIdentifier("er-diagram-show-views")
            if viewModel.hasJunctionTables {
                Toggle(String(localized: "Collapse Junction Tables"), isOn: $viewModel.collapseJunctions)
            }
            Divider()
            if let onBuildJoinQuery {
                Button(String(localized: "Build Join Query…"), action: onBuildJoinQuery)
                    .accessibilityIdentifier("er-diagram-build-join")
            }
            Button(String(localized: "Refresh")) {
                Task { await viewModel.refresh() }
            }
            .disabled(viewModel.isRefreshing)
            .accessibilityIdentifier("er-diagram-refresh")
        } label: {
            Label(String(localized: "Diagram Options"), systemImage: "ellipsis")
                .labelStyle(.iconOnly)
        }
        .menuIndicator(.hidden)
        .fixedSize()
        .help(String(localized: "Diagram Options"))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(localized: "Diagram Options"))
        .accessibilityIdentifier("er-diagram-options")
    }
}
