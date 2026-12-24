//
//  DataFileContentView.swift
//  TablePro
//

import SwiftUI
import TableProTabular
import TableProTheme

struct DataFileContentView: View {
    @ObservedObject var controller: DataFileController
    var onAddColumn: @MainActor @Sendable () -> Void = {}
    var onTryAgain: @MainActor () -> Void = {}
    var onShowInFinder: @MainActor () -> Void = {}

    var body: some View {
        VStack(spacing: 0) {
            content
            if controller.sheets.count > 1 {
                Divider()
                DataFileSheetTabs(controller: controller)
            }
            Divider()
            DataFileStatusBar(controller: controller)
        }
        .themeBackground(.windowBackdrop, native: Color(nsColor: .windowBackgroundColor))
    }

    @ViewBuilder
    private var content: some View {
        switch controller.loadState {
        case .idle, .loading:
            loadingView
                .gridStandInBackground()
        case .failed(let message):
            StatePane(Self.failureState(message: message, onTryAgain: onTryAgain, onShowInFinder: onShowInFinder))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .gridStandInBackground()
        case .loaded:
            ZStack {
                grid
                if controller.tableRows.rows.isEmpty, !controller.isQueryRunning {
                    emptyView
                }
            }
        }
    }

    private var loadingView: some View {
        VStack(spacing: 10) {
            ProgressView(value: controller.loadProgress)
                .progressViewStyle(.linear)
                .frame(width: 220)
            Text(String(format: String(localized: "Opening… %@"), controller.loadProgress.formatted(.percent.precision(.fractionLength(0)))))
                .font(.callout)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .combine)
    }

    private var grid: some View {
        DataGridView(model: controller.gridModel)
            .onAppear { controller.gridModel.configuration = configuration }
            .onChange(of: configuration) { controller.gridModel.configuration = $0 }
    }

    private var emptyView: some View {
        StatePane(Self.emptyState(for: controller, onAddColumn: onAddColumn))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .themeBackground(.gridBackground, native: Color(nsColor: .textBackgroundColor))
    }

    static func failureState(
        message: String,
        onTryAgain: @escaping @MainActor () -> Void,
        onShowInFinder: @escaping @MainActor () -> Void
    ) -> PaneState {
        .failed(PaneState.Failure(
            title: String(localized: "Couldn't Open the File"),
            message: message,
            primary: PaneAction(String(localized: "Try Again"), identifier: "data-file-retry", perform: onTryAgain),
            secondary: [
                PaneAction(String(localized: "Show in Finder"), identifier: "data-file-show-in-finder", perform: onShowInFinder),
            ]
        ))
    }

    // A file with rows that a filter, a search or Show These Rows hides offers the way back; an empty one offers the
    // first row and column.
    static func emptyState(for controller: DataFileController, onAddColumn: @escaping @MainActor @Sendable () -> Void) -> PaneState {
        guard controller.totalRowCount == 0 else {
            return .filteredEmpty(subject: nil, clear: { [weak controller] in
                controller?.showAllRows()
                controller?.clearFilters()
            }, edit: nil)
        }
        let editable = controller.isEditable && !controller.isBusy
        return .empty(PaneState.Empty(
            title: String(localized: "No Rows"),
            message: editable ? String(localized: "Add a row or a column to start filling in this file.") : nil,
            systemImage: "tablecells",
            primary: editable
                ? PaneAction(String(localized: "Add Row"), identifier: "data-file-empty-add-row") { [weak controller] in
                    controller?.appendRow()
                }
                : nil,
            secondary: editable
                ? [PaneAction(String(localized: "Add Column…"), identifier: "data-file-empty-add-column", perform: onAddColumn)]
                : []
        ))
    }

    private var configuration: DataGridConfiguration {
        Self.gridConfiguration(for: controller)
    }

    static func gridConfiguration(for controller: DataFileController) -> DataGridConfiguration {
        var config = DataGridConfiguration()
        let isEditable = controller.isEditable && !controller.isBusy
        config.showRowNumbers = true
        config.isEditable = isEditable
        config.supportsValueFilter = false
        config.appliesRowCopyFormat = true
        var commands: Set<DataGridCommand> = [
            .filterWithColumn, .hideColumns, .showRowsAsJSON, .exportResults, .freezeColumns, .displayAs,
        ]
        if isEditable {
            commands.formUnion([.addRow, .deleteRows, .pasteRows])
        }
        config.commands = commands
        return config
    }
}

struct DataFileSheetTabs: View {
    /// The HIG's limit for tabs, past which it asks for a pop-up menu instead.
    static let segmentedSheetLimit = 6

    @ObservedObject var controller: DataFileController

    var body: some View {
        HStack {
            if controller.sheets.count <= Self.segmentedSheetLimit {
                picker.viewSwitcherStyle()
            } else {
                picker.pickerStyle(.menu)
            }
            Spacer()
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
        .disabled(controller.isBusy)
    }

    private var picker: some View {
        Picker(String(localized: "Sheet"), selection: Binding(
            get: { controller.selectedSheetIndex },
            set: { controller.selectSheet($0) }
        )) {
            ForEach(Array(controller.sheets.enumerated()), id: \.offset) { index, sheet in
                Text(sheet.isHidden ? String(format: String(localized: "%@ (hidden)"), sheet.name) : sheet.name)
                    .tag(index)
            }
        }
        .labelsHidden()
        .fixedSize()
        .accessibilityLabel(String(localized: "Sheet"))
        .accessibilityIdentifier("data-file-sheet-picker")
    }
}
