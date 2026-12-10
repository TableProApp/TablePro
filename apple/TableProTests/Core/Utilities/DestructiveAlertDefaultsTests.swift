//
//  DestructiveAlertDefaultsTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct DestructiveAlertDefaultsTests {
    private static let escape = "\u{1B}"
    private static let returnKey = "\r"

    private func buttonCount(_ alert: NSAlert, withKeyEquivalent key: String) -> Int {
        alert.buttons.filter { $0.keyEquivalent == key }.count
    }

    // MARK: - Data File Delete

    @Test("Data file delete alert keeps Escape on cancel and takes Return off delete")
    func dataFileDeleteBindings() {
        let alert = DataFileDeleteConfirmation.makeAlert(messageText: "Delete this row?")
        #expect(alert.buttons.count == 2)
        #expect(alert.buttons[0].keyEquivalent != Self.returnKey)
        #expect(alert.buttons[1].keyEquivalent == Self.escape)
        #expect(buttonCount(alert, withKeyEquivalent: Self.returnKey) == 0)
        #expect(buttonCount(alert, withKeyEquivalent: Self.escape) == 1)
    }

    @Test("Data file delete alert marks the delete button destructive")
    func dataFileDeleteIsDestructive() {
        let alert = DataFileDeleteConfirmation.makeAlert(messageText: "Delete this column?")
        #expect(alert.buttons[0].hasDestructiveAction)
    }

    // MARK: - External Connection

    @Test("External link alert is an approval: Connect takes no key and Cancel takes Escape")
    func externalConnectionBindings() {
        let connection = DatabaseConnection(name: "External", type: .mysql)
        let alert = ExternalConnectionAlertPrompt.makeAlert(for: connection, offerAlwaysAllow: false)
        #expect(alert.buttons.count == 2)
        #expect(alert.buttons[0].keyEquivalent == "")
        #expect(alert.buttons[1].keyEquivalent == Self.escape)
        #expect(buttonCount(alert, withKeyEquivalent: Self.returnKey) == 0)
        #expect(alert.showsSuppressionButton == false)
    }

    // Changed on purpose (NA-42): "always" is NSAlert's suppression checkbox, not a third button between Connect and Cancel.
    @Test("Always Allow is the suppression checkbox, and Return still answers nothing")
    func externalConnectionWithAlwaysAllow() {
        let connection = DatabaseConnection(name: "External", type: .postgresql)
        let alert = ExternalConnectionAlertPrompt.makeAlert(for: connection, offerAlwaysAllow: true)
        #expect(alert.buttons.count == 2)
        #expect(alert.showsSuppressionButton)
        #expect(alert.buttons[1].keyEquivalent == Self.escape)
        #expect(buttonCount(alert, withKeyEquivalent: Self.returnKey) == 0)
    }

    @Test("Connecting is not presented as a destructive action")
    func externalConnectionIsNotDestructive() {
        let connection = DatabaseConnection(name: "External", type: .mysql)
        let alert = ExternalConnectionAlertPrompt.makeAlert(for: connection, offerAlwaysAllow: false)
        #expect(alert.buttons[0].hasDestructiveAction == false)
    }

    @Test("A checked suppression box turns Connect into Always Allow")
    func suppressionMeansAlwaysAllow() {
        let connect = AlertResult(role: .answer(0), suppressed: false, withdrawn: false)
        let always = AlertResult(role: .answer(0), suppressed: true, withdrawn: false)
        let cancel = AlertResult(role: .cancel, suppressed: true, withdrawn: false)
        #expect(ExternalConnectionAlertPrompt.decision(for: connect) == .connect)
        #expect(ExternalConnectionAlertPrompt.decision(for: always) == .alwaysAllow)
        #expect(ExternalConnectionAlertPrompt.decision(for: cancel) == .cancel)
    }

    // MARK: - Table Operations

    // Changed on purpose (Q2, HIG Alerts' Empty Trash rule): a drop the person chose keeps Return and is not red.
    @Test("Drop from the sidebar is a chosen command: Drop takes Return, Cancel takes Escape")
    func dropAlertBindings() {
        let prompt = TableOperationPrompt(
            operationType: .drop,
            tableName: "users",
            tableCount: 1,
            cascadeSupported: false,
            foreignKeyDisableSupported: false
        )
        let alert = AlertHelper.makeAlert(AlertContent(
            title: prompt.messageText,
            message: prompt.informativeText,
            kind: .command(prompt.confirmButtonTitle)
        ))
        #expect(alert.buttons[0].title == "Drop")
        #expect(alert.buttons[0].hasDestructiveAction == false)
        #expect(alert.buttons[0].keyEquivalent == Self.returnKey)
        #expect(alert.buttons[1].keyEquivalent == Self.escape)
    }

    // The binding is written rather than inferred, because `NSAlert` only recognises a cancel
    // button by its English title and a localized build stops matching.
    @Test("Every kind writes Escape on its Cancel")
    func cancelCarriesEscape() {
        for kind in [AlertKind.command("Drop"), .loss("Drop"), .unsaved(canSave: true), .approval(allow: "Allow", decline: "Huỷ")] {
            let alert = AlertHelper.makeAlert(AlertContent(title: "T", kind: kind))
            #expect(buttonCount(alert, withKeyEquivalent: Self.escape) == 1)
        }
    }
}
