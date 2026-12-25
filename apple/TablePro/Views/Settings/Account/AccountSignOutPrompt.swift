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
        let content = content(for: confirmation)
        let alert = AlertHelper.makeAlert(content)
        open = alert
        defer { open = nil }
        let response = await AlertHelper.response(to: alert, in: nil)
        return answer(to: confirmation, choice: AlertHelper.result(of: alert, kind: content.kind, response: response).answer)
    }

    // A Sign Out that throws something away takes no Return, so the loss is never one keystroke from the question.
    static func content(for confirmation: AccountSignOutConfirmation) -> AlertContent {
        let signOut = String(localized: "Sign Out")
        let kind: AlertKind
        if confirmation.asksAboutTeamChanges {
            kind = .choice([
                AlertChoice(String(localized: "Upload and Sign Out"), isDefault: true),
                AlertChoice(String(localized: "Discard and Sign Out"), isDestructive: true)
            ])
        } else {
            kind = confirmation.discardsSomething ? .loss(signOut) : .command(signOut)
        }
        return AlertContent(
            title: String(localized: "Sign Out of TablePro on This Mac?"),
            message: confirmation.message,
            kind: kind
        )
    }

    static func answer(to confirmation: AccountSignOutConfirmation, choice: Int?) -> AccountSignOutAnswer {
        switch choice {
        case 0: confirmation.asksAboutTeamChanges ? .upload : .discard
        case 1: .discard
        default: .cancel
        }
    }

    // Signed out another way while it asks: there is nothing left to answer.
    static func close() {
        guard let alert = open else { return }
        AlertHelper.withdraw(alert)
    }
}
