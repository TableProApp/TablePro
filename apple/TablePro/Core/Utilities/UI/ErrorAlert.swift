//
//  ErrorAlert.swift
//  TablePro
//

import AppKit
import TableProUIModels

// The alert for an `ErrorPresentation`: one button per recovery action, the first on Return, a way out on
// Escape, and the raw codes behind Show Details. That button toggles in place instead of ending the alert.
@MainActor
final class ErrorAlert: NSObject {
    let alert: NSAlert
    let actions: [RecoveryAction]
    private(set) var detailsButton: NSButton?
    private let details: String?

    init(_ presentation: ErrorPresentation, revealsDetails: Bool = false) {
        alert = NSAlert()
        actions = presentation.actions
        details = presentation.details
        super.init()

        alert.messageText = presentation.title
        alert.informativeText = AlertHelper.errorInformativeText(
            message: presentation.message,
            recoverySuggestion: presentation.recoverySuggestion
        )
        // NSAlert.h: the caution badge "should be used sparingly", for a possible loss of data.
        alert.alertStyle = presentation.losesData ? .critical : .warning

        for action in actions {
            alert.addButton(withTitle: action.title)
        }
        if actions.isEmpty {
            alert.addButton(withTitle: String(localized: "OK")).keyEquivalent = "\r"
        } else {
            alert.buttons.first?.keyEquivalent = "\r"
            AlertHelper.addCancelButton(to: alert, title: String(localized: "Cancel"))
        }

        guard presentation.offersDetails else { return }
        let button = alert.addButton(withTitle: String(localized: "Show Details"))
        button.keyEquivalent = ""
        button.target = self
        button.action = #selector(toggleDetails(_:))
        detailsButton = button
        if revealsDetails {
            showDetails(true)
        }
    }

    var showsDetails: Bool {
        alert.accessoryView != nil
    }

    func action(for response: NSApplication.ModalResponse) -> RecoveryAction? {
        let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
        return actions.indices.contains(index) ? actions[index] : nil
    }

    @objc func toggleDetails(_ sender: Any?) {
        showDetails(!showsDetails)
        alert.layout()
    }

    private func showDetails(_ shows: Bool) {
        alert.accessoryView?.removeFromSuperview()
        alert.accessoryView = shows ? details.map { TransferReportView(report: $0) } : nil
        detailsButton?.title = shows ? String(localized: "Hide Details") : String(localized: "Show Details")
    }
}
