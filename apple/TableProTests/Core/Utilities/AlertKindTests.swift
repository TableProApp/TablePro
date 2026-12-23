//
//  AlertKindTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProUIModels
import Testing

// HIG Alerts > Buttons: a command the person chose keeps Return (the Empty Trash rule), a loss they did not choose is
// red with no default, a request someone else made answers nothing on Return, and Cancel always takes Escape.
@MainActor
struct AlertKindTests {
    private static let escape = "\u{1B}"
    private static let returnKey = "\r"

    private func alert(_ kind: AlertKind) -> NSAlert {
        AlertHelper.makeAlert(AlertContent(title: "Title", message: "Message", kind: kind))
    }

    private func returnTakers(_ alert: NSAlert) -> [String] {
        alert.buttons.filter { $0.keyEquivalent == Self.returnKey }.map(\.title)
    }

    private func escapeTakers(_ alert: NSAlert) -> [String] {
        alert.buttons.filter { $0.keyEquivalent == Self.escape }.map(\.title)
    }

    @Test("A chosen command: the verb takes Return and is not red, Cancel takes Escape")
    func command() {
        let alert = alert(.command("Roll Back"))
        #expect(alert.buttons.map(\.title) == ["Roll Back", "Cancel"])
        #expect(returnTakers(alert) == ["Roll Back"])
        #expect(escapeTakers(alert) == ["Cancel"])
        #expect(alert.buttons.allSatisfy { !$0.hasDestructiveAction })
        #expect(alert.alertStyle == .warning)
    }

    @Test("A loss not chosen: the verb is red, nothing takes Return, Cancel takes Escape")
    func loss() {
        let alert = alert(.loss("Quit Anyway"))
        #expect(alert.buttons.map(\.title) == ["Quit Anyway", "Cancel"])
        #expect(returnTakers(alert).isEmpty)
        #expect(escapeTakers(alert) == ["Cancel"])
        #expect(alert.buttons[0].hasDestructiveAction)
    }

    @Test("A loss with its own keep button gives that button Escape")
    func lossWithKeep() {
        let alert = alert(.loss("Reload", keep: "Keep Changes"))
        #expect(alert.buttons.map(\.title) == ["Reload", "Keep Changes"])
        #expect(escapeTakers(alert) == ["Keep Changes"])
        #expect(returnTakers(alert).isEmpty)
    }

    @Test("A command and a choice can word their own way out, which keeps Escape and reads as Cancel")
    func ownWayOut() {
        let command = AlertKind.command("Stop Reset", cancel: "Keep Waiting")
        #expect(alert(command).buttons.map(\.title) == ["Stop Reset", "Keep Waiting"])
        #expect(escapeTakers(alert(command)) == ["Keep Waiting"])
        #expect(command.role(for: .alertSecondButtonReturn) == .cancel)

        let choice = AlertKind.choice([AlertChoice("Buy", isDefault: true), AlertChoice("Sign In")], cancel: "Not Now")
        #expect(alert(choice).buttons.map(\.title) == ["Buy", "Sign In", "Not Now"])
        #expect(escapeTakers(alert(choice)) == ["Not Now"])
    }

    @Test("An acknowledgement is one button on Return, OK unless it says what it does")
    func acknowledgement() {
        #expect(alert(.acknowledge()).buttons.map(\.title) == ["OK"])
        #expect(alert(.acknowledge("Close")).buttons.map(\.title) == ["Close"])
        #expect(returnTakers(alert(.acknowledge("Close"))) == ["Close"])
    }

    @Test("Unsaved edits: Save on Return, Cancel on Escape, Don't Save red on Command-D")
    func unsaved() throws {
        let alert = alert(.unsaved(canSave: true))
        #expect(alert.buttons.map(\.title) == ["Save", "Cancel", "Don't Save"])
        #expect(returnTakers(alert) == ["Save"])
        #expect(escapeTakers(alert) == ["Cancel"])
        let dontSave = try #require(alert.buttons.last)
        #expect(dontSave.hasDestructiveAction)
        #expect(dontSave.keyEquivalent == "d")
        #expect(dontSave.keyEquivalentModifierMask == .command)
        #expect(AlertKind.unsaved(canSave: true).role(for: .alertThirdButtonReturn) == .answer(1))
    }

    @Test("With Save blocked, Return picks nothing")
    func unsavedBlocked() {
        let alert = alert(.unsaved(canSave: false))
        #expect(alert.buttons.map(\.title) == ["Cancel", "Don't Save"])
        #expect(returnTakers(alert).isEmpty)
        #expect(AlertKind.unsaved(canSave: false).role(for: .alertSecondButtonReturn) == .answer(1))
    }

    @Test("A choice keeps the kept outcomes first, then Cancel, then the loss")
    func choice() {
        let kind = AlertKind.choice([
            AlertChoice("Commit", isDefault: true),
            AlertChoice("Roll Back", isDestructive: true),
        ])
        let alert = alert(kind)
        #expect(alert.buttons.map(\.title) == ["Commit", "Cancel", "Roll Back"])
        #expect(returnTakers(alert) == ["Commit"])
        #expect(escapeTakers(alert) == ["Cancel"])
        #expect(alert.buttons[2].hasDestructiveAction)
        #expect(alert.buttons[2].keyEquivalent.isEmpty)
        #expect(kind.role(for: .alertFirstButtonReturn) == .answer(0))
        #expect(kind.role(for: .alertSecondButtonReturn) == .cancel)
        #expect(kind.role(for: .alertThirdButtonReturn) == .answer(1))
    }

    @Test("An approval answers nothing on Return, and its refusal takes Escape")
    func approval() {
        let alert = alert(.approval(allow: "Allow", decline: "Don’t Allow"))
        #expect(alert.buttons.map(\.title) == ["Allow", "Don’t Allow"])
        #expect(returnTakers(alert).isEmpty)
        #expect(escapeTakers(alert) == ["Don’t Allow"])
        #expect(!alert.buttons[0].hasDestructiveAction)

        let changedKey = self.alert(.approval(allow: "Connect Anyway", decline: "Cancel", allowIsDestructive: true))
        #expect(changedKey.buttons[0].hasDestructiveAction)
        #expect(returnTakers(changedKey).isEmpty)
    }

    @Test("A withdrawn prompt and a closed sheet read as Cancel")
    func withdrawnReadsAsCancel() {
        #expect(AlertKind.command("Delete").role(for: .abort) == .cancel)
        #expect(AlertKind.approval(allow: "Allow", decline: "Cancel").role(for: .stop) == .cancel)
    }

    @Test("The suppression checkbox is NSAlert's own, shown only when asked for")
    func suppression() {
        let shown = AlertHelper.makeAlert(AlertContent(title: "T", kind: .approval(allow: "Connect", decline: "Cancel"), suppression: "Always allow"))
        #expect(shown.showsSuppressionButton)
        #expect(shown.suppressionButton?.title == "Always allow")
        #expect(shown.suppressionButton?.state == .off)
        #expect(!alert(.command("Delete")).showsSuppressionButton)
    }

    @Test("A failure takes the caution badge only when data may be lost")
    func failureBadge() {
        let plain = ErrorAlert(ErrorPresentation(title: "Couldn't Save", message: "Disk full."))
        #expect(plain.alert.alertStyle == .warning)
        let losing = ErrorAlert(ErrorPresentation(title: "Couldn't Save", message: "Disk full.", losesData: true))
        #expect(losing.alert.alertStyle == .critical)
        #expect(ErrorPresentation(title: "T", message: "M").losingData().losesData)
    }

    @Test("A failure with fixes puts the first on Return and Cancel on Escape")
    func failureKeys() {
        let alert = ErrorAlert(ErrorPresentation(title: "T", message: "M", actions: [.editConnection, .retry])).alert
        #expect(returnTakers(alert) == [RecoveryAction.editConnection.title])
        #expect(escapeTakers(alert) == [String(localized: "Cancel")])
    }
}
