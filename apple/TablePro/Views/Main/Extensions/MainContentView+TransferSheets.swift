//
//  MainContentView+TransferSheets.swift
//  TablePro
//

import SwiftUI

// Apart from `sheetContent(for:)`, which they made more than twice as long.
extension MainContentView {
    @ViewBuilder
    func transferSheetContent(for sheet: ActiveSheet, dismiss dismissBinding: Binding<Bool>) -> some View {
        switch sheet {
        case .exportDialog:
            let exportConnection = exportConnection
            ExportDialog(
                isPresented: dismissBinding,
                mode: .tables(
                    connection: exportConnection,
                    preselection: coordinator.exportPreselection
                        ?? coordinator.exportPreselection(of: coordinator.selectedTablesForExport)
                ),
                sidebarTables: tables,
                initialFormatId: coordinator.exportFormatId,
                sheetWork: coordinator.sheetWork
            )
        case .exportQueryResults:
            if let tab = coordinator.tabManager.selectedTab {
                let selection = coordinator.pendingResultExportSelection
                let request = coordinator.makeQueryResultExportRequest(
                    for: tab,
                    connection: connectionWithCurrentDatabase,
                    explicitSelectedRowIDs: selection?.rowIDs,
                    preferSelected: selection?.preferSelected ?? false
                )
                ExportDialog(
                    isPresented: dismissBinding,
                    mode: .queryResult(request),
                    sheetWork: coordinator.sheetWork,
                    onCopy: { exportCopyNotice = $0 }
                )
            }
        case .exportDataSource(let request):
            ExportDialog(
                isPresented: dismissBinding,
                mode: .dataSource(request),
                sheetWork: coordinator.sheetWork,
                onCopy: { exportCopyNotice = $0 }
            )
        case .importDialog(let formatId):
            ImportDialog(
                isPresented: dismissBinding,
                connection: connection,
                initialFileURL: coordinator.importFile?.url,
                initialFormatId: formatId
            )
        case .rowImport(let formatId):
            if let handoff = coordinator.importFile {
                RowImportSheet(
                    isPresented: dismissBinding,
                    connection: connection,
                    fileURL: handoff.url,
                    sourceName: handoff.sourceName,
                    formatId: formatId,
                    target: handoff.target,
                    onOpenTable: { [coordinator] imported in coordinator.openImportedTable(imported) }
                )
            }
        case .rowImportBatch:
            if let batch = coordinator.importBatch {
                RowImportBatchSheet(
                    isPresented: dismissBinding,
                    connection: connection,
                    files: batch.files,
                    leftOut: batch.leftOut
                )
            }
        case .backupDatabase(let databases):
            BackupDatabaseFlow(
                isPresented: dismissBinding,
                connection: connectionWithCurrentDatabase,
                initialDatabase: DatabaseManager.shared.session(for: connection.id)?.browseDatabase
                    ?? connection.database,
                preselectedDatabases: databases
            )
        case .restoreDatabase(let fileURL):
            RestoreDatabaseFlow(
                isPresented: dismissBinding,
                connection: connectionWithCurrentDatabase,
                initialDatabase: DatabaseManager.shared.session(for: connection.id)?.browseDatabase
                    ?? connection.database,
                sourceURL: fileURL
            )
        default:
            EmptyView()
        }
    }
}
