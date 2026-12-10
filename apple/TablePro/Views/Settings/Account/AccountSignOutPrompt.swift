//
//  AccountSignOutPrompt.swift
//  TablePro
//

import AppKit

internal enum AccountSignOutAnswer: Equatable {
    case upload
    case discard
    case cancel
}

// Sign Out's question, on the window in front or on its own: the flow that asks owns it, not the Settings window.
@MainActor
internal enum AccountSignOutPrompt {
    private static var open: NSAlert?

    static func ask(_ confirmation: AccountSignOutConfirmation) async -> AccountSignOutAnswer {
        let (alert, answers) = makeAlert(confirmation)
        open = alert
        defer { open = nil }
        let response = await AlertHelper.response(to: alert, in: nil)
        let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
        return answers.indices.contains(index) ? answers[index] : .cancel
    }

    // A Sign Out that throws something away takes no Return, so the loss is never one keystroke from the question.
    static func makeAlert(_ confirmation: AccountSignOutConfirmation) -> (NSAlert, [AccountSignOutAnswer]) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Sign Out of TablePro on This Mac?")
        alert.informativeText = confirmation.message
        let answers: [AccountSignOutAnswer]
        if !confirmation.asksAboutTeamChanges {
            let signOut = alert.addButton(withTitle: String(localized: "Sign Out"))
            if confirmation.discardsSomething {
                signOut.hasDestructiveAction = true
                signOut.keyEquivalent = ""
            }
            answers = [.discard]
        } else {
            alert.addButton(withTitle: String(localized: "Upload and Sign Out"))
            alert.addButton(withTitle: String(localized: "Discard and Sign Out")).hasDestructiveAction = true
            answers = [.upload, .discard]
        }
        _ = AlertHelper.addCancelButton(to: alert, title: String(localized: "Cancel"))
        return (alert, answers)
    }

    // Signed out another way while it asks: there is nothing left to answer.
    static func close() {
        guard let alert = open else { return }
        if let parent = alert.window.sheetParent {
            parent.endSheet(alert.window, returnCode: .cancel)
        } else {
            NSApp.stopModal(withCode: .cancel)
        }
    }
}
