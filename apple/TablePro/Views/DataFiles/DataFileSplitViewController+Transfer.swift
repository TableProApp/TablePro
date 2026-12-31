//
//  DataFileSplitViewController+Transfer.swift
//  TablePro
//

import AppKit

extension DataFileSplitViewController {
    func presentExport(selectedKeys: [Int]? = nil) {
        guard let window = view.window,
              let request = controller.exportRequest(
                  title: exportTitle, suggestedFileName: exportFileName, selectedKeys: selectedKeys
              ) else { return }
        exportPresenter.present(request, on: window)
    }

    func dismissTransientUI() {
        exportPresenter.dismiss()
        statisticsPopover?.close()
        statisticsPopover = nil
        dismissSheet()
    }

    func importTargets() -> [ConnectedSessionSummary] {
        ConnectedSessionDirectory.connectedSessions().filter { !$0.isReadOnly }
    }

    func presentImportIntoTable() {
        let targets = importTargets()
        guard !targets.isEmpty else { return }
        presentDialog(DataFileImportTargetSheet(
            targets: targets,
            onContinue: { [weak self] target in
                self?.dismissSheet()
                self?.beginImport(into: target)
            },
            onCancel: { [weak self] in self?.dismissSheet() }
        ))
    }

    private func beginImport(into target: ConnectedSessionSummary) {
        guard let coordinator = ConnectedSessionDirectory.coordinator(for: target.id) else {
            presentImportFailure(String(localized: "That connection is no longer open."))
            return
        }
        if let refusal = coordinator.rowImportRefusal(formatId: controller.importFormat.formatId) {
            presentImportFailure(refusal.localizedDescription)
            return
        }
        controller.prepareImportSnapshot { [weak self] snapshot in
            self?.handOff(snapshot, to: target)
        }
    }

    private func handOff(_ snapshot: DataFileImportSnapshot, to target: ConnectedSessionSummary) {
        guard let coordinator = ConnectedSessionDirectory.coordinator(for: target.id) else {
            ImportFileHandoff(url: snapshot.url, ownsFile: true).discard()
            presentImportFailure(String(localized: "That connection is no longer open."))
            return
        }
        guard let refusal = coordinator.presentRowImport(
            of: snapshot.url,
            formatId: snapshot.formatId,
            ownsFile: true,
            sourceName: importSourceName
        ) else {
            return
        }
        ImportFileHandoff(url: snapshot.url, ownsFile: true).discard()
        if case .importNotSupported = refusal { return }
        presentImportFailure(refusal.localizedDescription)
    }

    private func presentImportFailure(_ message: String) {
        AlertHelper.showError(
            title: String(format: String(localized: "Couldn't Import “%@”"), importSourceName),
            message: message,
            window: view.window
        )
    }

    /// The rows reach the sheet through a snapshot with a generated name, so the sheet is told the
    /// name of the file the user opened.
    private var importSourceName: String {
        dataFileDocument?.fileURL?.lastPathComponent
            ?? dataFileDocument?.displayName
            ?? String(localized: "Data File")
    }

    private var exportTitle: String {
        dataFileDocument?.displayName ?? String(localized: "Data File")
    }

    private var exportFileName: String {
        guard let url = dataFileDocument?.fileURL else { return String(localized: "Untitled") }
        return url.deletingPathExtension().lastPathComponent
    }
}
