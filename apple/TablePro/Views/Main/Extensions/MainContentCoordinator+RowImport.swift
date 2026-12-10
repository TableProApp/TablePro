//
//  MainContentCoordinator+RowImport.swift
//  TablePro
//

import AppKit
import Foundation
import TableProUIModels

internal extension ActiveSheet {
    var carriesImportFile: Bool {
        switch self {
        case .importDialog, .rowImport:
            return true
        default:
            return false
        }
    }
}

internal extension MainContentCoordinator {
    func rowImportRefusal(formatId: String) -> RowImportRefusal? {
        RowImportEligibility.refusal(
            formatId: formatId,
            databaseType: connection.type,
            connectionName: connection.name,
            safeModeLevel: safeModeLevel,
            isPresentingSheet: isPresentingSheet,
            lookup: importFormatLookup
        )
    }

    @discardableResult
    func presentRowImport(
        of fileURL: URL,
        formatId: String,
        ownsFile: Bool,
        sourceName: String? = nil
    ) -> RowImportRefusal? {
        if let refusal = rowImportRefusal(formatId: formatId) {
            if case .importNotSupported = refusal {
                revealWorkspace()
                reportImportRefusal(refusal)
            }
            return refusal
        }
        revealWorkspace()
        releaseImportFile()
        importFile = ImportFileHandoff(url: fileURL, ownsFile: ownsFile, sourceName: sourceName)
        activeSheet = .rowImport(formatId: formatId)
        return nil
    }

    /// A folder holding a single file a row format reads opens the sheet for one file. Files no row format reads
    /// are named in the batch sheet, or in an alert when nothing else is left.
    func presentRowImportBatch(_ resolution: ImportBatchFiles.Resolution) {
        guard let first = resolution.files.first else {
            presentError(
                ErrorPresentation(
                    title: String(localized: "Nothing to Import"),
                    message: String(
                        format: String(localized: "None of these files import into a table: %@."),
                        resolution.leftOut.map(\.lastPathComponent).formatted(.list(type: .and))
                    )
                ),
                workspaceWindow
            )
            return
        }
        releaseImportFile()
        if resolution.files.count == 1, resolution.leftOut.isEmpty {
            importFile = ImportFileHandoff(url: first.url, ownsFile: false)
            activeSheet = .rowImport(formatId: first.formatId)
            return
        }
        importBatch = resolution
        activeSheet = .rowImportBatch
    }

    func reportImportRefusal(_ refusal: RowImportRefusal) {
        guard case .importNotSupported = refusal else { return }
        presentError(
            ErrorPresentation(title: String(localized: "Import Not Supported"), message: refusal.localizedDescription),
            workspaceWindow
        )
    }

    func releaseImportFile() {
        guard let handoff = importFile else { return }
        importFile = nil
        handoff.discard()
    }

    func releaseImportFileUnlessImporting() {
        guard activeSheet?.carriesImportFile != true else { return }
        releaseImportFile()
    }

    var workspaceWindow: NSWindow? {
        guard let splitViewController, splitViewController.isViewLoaded else { return contentWindow }
        return splitViewController.view.window ?? contentWindow
    }

    private func revealWorkspace() {
        splitViewController?.selectHostedConnection(connectionId)
        WindowManager.shared.bringToFront(workspaceWindow)
    }
}
