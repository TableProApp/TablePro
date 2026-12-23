//
//  RiskyChoiceKeyTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

// HIG Alerts: a loss the person did not choose is destructive with no default, a check by eye has no default, and
// Cancel takes Escape, never Return.
@MainActor
struct RiskyChoiceKeyTests {
    private func button(_ title: String, in alert: NSAlert) throws -> NSButton {
        try #require(alert.buttons.first { $0.title == title }, "no \(title)")
    }

    private func noButtonTakesReturn(_ alert: NSAlert) -> Bool {
        alert.buttons.allSatisfy { $0.keyEquivalent != "\r" }
    }

    @Test("The theme editor's save failure: leaving without saving is destructive, nothing takes Return")
    func themeSaveFailure() throws {
        for title in ["Close Without Saving", "Quit Without Saving"] {
            let alert = ThemeEditorWindows.discardAlert(name: "Night", reason: "Disk full", discardTitle: title)
            let discard = try button(title, in: alert)
            #expect(discard.hasDestructiveAction)
            #expect(alert.buttons.first === discard)
            #expect(try button("Cancel", in: alert).keyEquivalent == "\u{1B}")
            #expect(noButtonTakesReturn(alert))
        }
    }

    @Test("A data file changed on disk: Reload drops the edits, so it is destructive and takes no Return")
    func dataFileReload() throws {
        let alert = DataFileDocument.externalChangeAlert(fileName: "orders.csv")
        let reload = try button("Reload", in: alert)
        #expect(alert.messageText == "“orders.csv” Changed on Disk")
        #expect(reload.hasDestructiveAction)
        #expect(alert.buttons.first === reload)
        #expect(try button("Keep My Changes", in: alert).keyEquivalent == "\u{1B}")
        #expect(noButtonTakesReturn(alert))
    }

    @Test("A Sign Out that discards something takes no Return; one that loses nothing keeps it")
    func signOut() throws {
        let discarding = AccountSignOutConfirmation(teamChanges: [], removesOfflineFile: true)
        let risky = AlertHelper.makeAlert(AccountSignOutPrompt.content(for: discarding))
        let signOut = try button("Sign Out", in: risky)
        #expect(AccountSignOutPrompt.answer(to: discarding, choice: 0) == .discard)
        #expect(signOut.hasDestructiveAction)
        #expect(noButtonTakesReturn(risky))
        #expect(try button("Cancel", in: risky).keyEquivalent == "\u{1B}")

        let harmless = AccountSignOutConfirmation(teamChanges: [], removesOfflineFile: false)
        let plain = AlertHelper.makeAlert(AccountSignOutPrompt.content(for: harmless))
        #expect(try button("Sign Out", in: plain).keyEquivalent == "\r")
    }

    @Test("Sign Out with changes to upload: Upload takes Return, Discard is red and last, and each answers for itself")
    func signOutWithTeamChanges() {
        let confirmation = AccountSignOutConfirmation(teamChanges: ["Orders"], removesOfflineFile: false)
        #expect(AccountSignOutPrompt.answer(to: confirmation, choice: 0) == .upload)
        #expect(AccountSignOutPrompt.answer(to: confirmation, choice: 1) == .discard)
        #expect(AccountSignOutPrompt.answer(to: confirmation, choice: nil) == .cancel)
        let alert = AlertHelper.makeAlert(AccountSignOutPrompt.content(for: confirmation))
        #expect(alert.buttons.map(\.title) == ["Upload and Sign Out", "Cancel", "Discard and Sign Out"])
        #expect(alert.buttons.first?.keyEquivalent == "\r")
        #expect(alert.buttons.last?.hasDestructiveAction == true)
    }

    @Test("Words Match and Confirm in the key checks take no Return, and Cancel takes Escape")
    func identityChecks() {
        let keys = [
            TeamKeyChangeSheet.wordsMatchKeys,
            AccountApprovalSheet.wordsMatchKeys,
            TeamMemberConfirmSheet.confirmKeys,
            TeamRestartHeldSheet.wordsMatchKeys
        ]
        for key in keys {
            #expect(key.primary == .none)
            #expect(key.cancel == .cancelAction)
        }
    }
}
