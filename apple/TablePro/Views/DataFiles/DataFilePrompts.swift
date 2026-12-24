//
//  DataFilePrompts.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProTabular

// Commands that need a value ask in a small sheet on the window, never an alert with a bare field (HIG Alerts).
extension DataFileSplitViewController {
    func presentDialog<Content: View>(_ content: Content) {
        guard sheetController == nil, view.window?.attachedSheet == nil else {
            NSSound.beep()
            return
        }
        let host = NSHostingController(rootView: content)
        host.sizingOptions = [.preferredContentSize]
        presentSheet(host)
    }

    func askColumnName(
        title: String,
        confirmTitle: String,
        initial: String = "",
        requiresName: Bool = true,
        completion: @escaping @MainActor (String) -> Void
    ) {
        presentDialog(DataFileColumnNameSheet(
            title: title,
            confirmTitle: confirmTitle,
            initial: initial,
            requiresName: requiresName,
            onConfirm: { [weak self] name in
                self?.dismissSheet()
                completion(name)
            },
            onCancel: { [weak self] in self?.dismissSheet() }
        ))
    }

    func askSplit(_ id: TabularColumnID) {
        guard let name = controller.columnNames.name(for: id) else { return }
        let samples = controller.samples(of: [id], limit: DataFileColumnPreview.rowLimit).compactMap { $0.first }
        presentDialog(DataFileSplitSheet(
            columnName: name,
            samples: samples,
            onSplit: { [weak self] separator in
                self?.dismissSheet()
                self?.controller.splitColumn(id, separator: separator)
            },
            onCancel: { [weak self] in self?.dismissSheet() }
        ))
    }

    func askMerge(_ left: TabularColumnID, with right: TabularColumnID) {
        guard let leftName = controller.columnNames.name(for: left),
              let rightName = controller.columnNames.name(for: right) else { return }
        presentDialog(DataFileMergeSheet(
            leftName: leftName,
            rightName: rightName,
            samples: controller.samples(of: [left, right], limit: DataFileColumnPreview.rowLimit),
            onMerge: { [weak self] separator in
                self?.dismissSheet()
                self?.controller.mergeColumn(left, with: right, separator: separator)
            },
            onCancel: { [weak self] in self?.dismissSheet() }
        ))
    }
}

@MainActor
enum DataFileDeleteConfirmation {
    static func rowDeleteTitle(count: Int) -> String {
        count == 1
            ? String(localized: "Delete this row?")
            : String.localizedStringWithFormat(String(localized: "Delete %lld rows?"), count)
    }

    static func makeAlert(messageText: String) -> NSAlert {
        AlertHelper.makeAlert(AlertContent(title: messageText, kind: .loss(String(localized: "Delete"))))
    }

    static func confirm(messageText: String, window: NSWindow?, proceed: @escaping @MainActor () -> Void) {
        AlertHelper.present(makeAlert(messageText: messageText), in: window) { response in
            guard response == .alertFirstButtonReturn else { return }
            proceed()
        }
    }
}
