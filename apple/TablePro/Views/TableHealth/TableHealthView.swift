import SwiftUI

@MainActor
struct TableHealthActions {
    let openTable: (TableHealthFinding) -> Void
    let openInEditor: (String) -> Void
    let saveFixScript: (String) -> Void
    let export: () -> Void
}

struct TableHealthView: View {
    @ObservedObject var viewModel: TableHealthViewModel
    let databaseName: String
    let databaseType: DatabaseType
    let actions: TableHealthActions

    // The scaffold stacks its bar in a VStack: a safeAreaInset does not reach a List hosted inside the split view.
    var body: some View {
        ToolScaffold(
            scope: databaseName.isEmpty ? nil : databaseName,
            state: state,
            refresh: ToolRefresh(
                isRefreshing: viewModel.isRefreshing,
                lastUpdated: viewModel.lastRefreshDate,
                identifier: "table-health-refresh-button"
            ) {
                Task { await viewModel.refresh() }
            }
        ) {
            if viewModel.isSupported, !viewModel.needsDatabase {
                TableHealthPaneControls(viewModel: viewModel, databaseType: databaseType, actions: actions)
            }
        } content: {
            VStack(spacing: 0) {
                notices
                findings
            }
        }
        .task { await viewModel.loadIfNeeded() }
    }

    private var state: PaneState? {
        if !viewModel.isSupported {
            return .unavailable(PaneState.Unavailable(
                title: String(format: String(localized: "Not Available for %@"), databaseType.rawValue),
                message: String(localized: "Table health is available for PostgreSQL, MySQL and MariaDB."),
                systemImage: "stethoscope"
            ))
        }
        if viewModel.needsDatabase {
            return .unavailable(PaneState.Unavailable(
                title: String(localized: "No Database Selected"),
                message: TableHealthError.noDatabase.errorDescription,
                systemImage: "cylinder"
            ))
        }
        guard viewModel.report == nil else { return nil }
        if let error = viewModel.loadError {
            return .failed(PaneState.Failure(
                title: String(localized: "Couldn't Read Table Health"),
                message: RevealedText(error).plainText,
                primary: PaneAction(String(localized: "Try Again"), identifier: "table-health-retry") {
                    Task { await viewModel.refresh() }
                }
            ))
        }
        return .loading(PaneState.Loading(
            title: String(format: String(localized: "Checking tables in %@"), databaseName)
        ))
    }

    // The last findings stay on screen under these, so each says what did not update and offers it again.
    private var notices: some View {
        ForEach(viewModel.notices) { notice in
            NoticeBar(
                severity: .warning,
                message: notice.title,
                detail: notice.detail,
                actions: [
                    PaneAction(String(localized: "Try Again"), identifier: "\(notice.identifier)-retry") {
                        Task { await viewModel.refresh() }
                    }
                ],
                detailLineLimit: 3
            )
            .accessibilityIdentifier(notice.identifier)
            Divider()
        }
    }

    private var findings: some View {
        AutosavingSplitView(
            autosaveName: "com.TablePro.tableHealth.checksFindings",
            primaryMinimum: TableHealthLayoutMetrics.checksListMinimumWidth,
            primaryMaximum: TableHealthLayoutMetrics.checksListMaximumWidth,
            secondaryMinimum: TableHealthLayoutMetrics.findingsMinimumWidth,
            collapsesPrimaryWhenTight: true
        ) {
            TableHealthChecksList(viewModel: viewModel)
        } secondary: {
            AutosavingSplitView(
                autosaveName: "com.TablePro.tableHealth.findingsDetail",
                isVertical: false,
                primaryMinimum: TableHealthLayoutMetrics.findingsMinimumHeight,
                secondaryMinimum: TableHealthLayoutMetrics.previewMinimumHeight,
                primaryHoldingPriority: .splitPaneFlexible
            ) {
                TableHealthFindingsPane(viewModel: viewModel, databaseType: databaseType, actions: actions)
            } secondary: {
                TableHealthPreviewPane(viewModel: viewModel, databaseType: databaseType, actions: actions)
            }
        }
    }
}
