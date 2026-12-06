//
//  ManualCommitMenuTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct ManualCommitMenuTests {
    private func databaseMenu() throws -> NSMenu {
        let bar = MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
        return try #require(bar.items.first { $0.title == String(localized: "Database") }?.submenu)
    }

    private func transactionMenu() throws -> NSMenu {
        try #require(try databaseMenu().items.first { $0.title == String(localized: "Transaction") }?.submenu)
    }

    private func enabled(_ selector: Selector, _ context: MenuValidationContext) -> Bool {
        MainSplitViewController.isEnabled(selector, context: context)
    }

    @Test("Database > Transaction follows Safe Mode Level and holds Manual Commit, its footnotes, Commit and Roll Back")
    func itemsFollowSafeModeLevel() throws {
        let database = try databaseMenu().items
        let safeMode = try #require(database.firstIndex { $0.title == String(localized: "Safe Mode Level") })
        #expect(database[safeMode + 1].title == String(localized: "Transaction"))

        let items = try transactionMenu().items
        try #require(items.count == 5)
        #expect(items[0].title == String(localized: "Manual Commit"))
        #expect(items[0].action == #selector(MainSplitViewController.toggleManualCommit(_:)))
        #expect(items[1].identifier == DatabaseMenuBuilder.manualCommitFootnoteIdentifier)
        #expect(items[1].isHidden)
        #expect(items[2].identifier == DatabaseMenuBuilder.manualCommitUnavailableFootnoteIdentifier)
        #expect(items[2].title == ManualCommit.unavailableExplanation)
        #expect(items[2].isHidden)
        #expect(items[3].title == String(localized: "Commit Transaction"))
        #expect(items[3].action == #selector(MainSplitViewController.commitOpenTransaction(_:)))
        #expect(items[4].title == String(localized: "Roll Back Transaction"))
        #expect(items[4].action == #selector(MainSplitViewController.rollBackOpenTransaction(_:)))
    }

    @Test("The footnotes are laid out only when validation first shows one")
    func footnoteWrapsWhenShown() throws {
        let items = try transactionMenu().items
        let footnotes = items.filter { item in
            item.identifier.map { MainSplitViewController.manualCommitFootnotes.contains($0) } ?? false
        }
        try #require(footnotes.count == 2)
        #expect(footnotes.allSatisfy { $0.attributedTitle == nil })

        let unavailable = DatabaseMenuBuilder.manualCommitUnavailableFootnoteIdentifier
        MainSplitViewController.showManualCommitFootnote(unavailable, among: items)

        let shown = try #require(footnotes.first { $0.identifier == unavailable })
        let other = try #require(footnotes.first { $0.identifier != unavailable })
        #expect(!shown.isHidden)
        let lines = try #require(shown.attributedTitle?.string.components(separatedBy: "\n"))
        #expect(lines.count > 1)
        #expect(lines.joined(separator: " ") == ManualCommit.unavailableExplanation)
        #expect(other.isHidden)
        #expect(other.attributedTitle == nil)

        MainSplitViewController.showManualCommitFootnote(nil, among: items)
        #expect(shown.isHidden)
        #expect(shown.attributedTitle?.string == lines.joined(separator: "\n"))
    }

    @Test("Commit and Roll Back Transaction are Keyboard rows with no default chord")
    func transactionCommandsShipUnbound() throws {
        for action in [ShortcutAction.commitTransaction, .rollbackTransaction] {
            #expect(KeyboardSettings.defaultShortcuts[action] == nil)
            let item = try #require(try transactionMenu().items.first { $0.identifier == MenuItemFactory.identifier(for: action) })
            #expect(item.keyEquivalent.isEmpty)
        }
    }

    @Test("Manual Commit needs a connection that can hold a transaction, and stays enabled while on")
    func manualCommitEnablement() {
        let toggle = #selector(MainSplitViewController.toggleManualCommit(_:))
        var context = MenuValidationContext()
        context.transaction.isAvailable = true
        context.transaction.canHoldTransactions = true
        #expect(!enabled(toggle, context))

        context.isConnected = true
        #expect(enabled(toggle, context))

        context.transaction.canHoldTransactions = false
        #expect(!enabled(toggle, context))

        context.transaction.isManualCommitOn = true
        #expect(enabled(toggle, context))
    }

    @Test("Where DDL commits on its own, Manual Commit is disabled with its footnote, even when stored on")
    func manualCommitUnavailable() {
        let toggle = #selector(MainSplitViewController.toggleManualCommit(_:))
        var context = MenuValidationContext()
        context.isConnected = true
        context.transaction.canHoldTransactions = true
        context.transaction.isManualCommitOn = true
        #expect(!enabled(toggle, context))
        #expect(MainSplitViewController.shownManualCommitFootnote(context.transaction, isConnected: true)
            == DatabaseMenuBuilder.manualCommitUnavailableFootnoteIdentifier)
        #expect(MainSplitViewController.shownManualCommitFootnote(context.transaction, isConnected: false) == nil)
    }

    @Test("The reporting footnote shows only where the engine can hold but its driver can't report, while off")
    func reportingFootnote() {
        var state = TransactionMenuState()
        state.isAvailable = true
        #expect(MainSplitViewController.shownManualCommitFootnote(state, isConnected: true)
            == DatabaseMenuBuilder.manualCommitFootnoteIdentifier)
        state.canHoldTransactions = true
        #expect(MainSplitViewController.shownManualCommitFootnote(state, isConnected: true) == nil)
        state.canHoldTransactions = false
        state.isManualCommitOn = true
        #expect(MainSplitViewController.shownManualCommitFootnote(state, isConnected: true) == nil)
    }

    @Test("Commit needs an open transaction it may commit; Roll Back needs any held transaction")
    func commitAndRollBackEnablement() {
        let commit = #selector(MainSplitViewController.commitOpenTransaction(_:))
        let rollBack = #selector(MainSplitViewController.rollBackOpenTransaction(_:))
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(commit, context))
        #expect(!enabled(rollBack, context))

        context.transaction.holdsTransaction = true
        #expect(!enabled(commit, context))
        #expect(enabled(rollBack, context))

        context.transaction.canCommit = true
        #expect(enabled(commit, context))
    }

    // The level is the gate's, managed floor included, so Commit is never offered for the gate to refuse.
    @Test("Commit is offered for an open hold below the effective Read-Only, never for an aborted one")
    func commitFollowsSafeModeAndState() {
        #expect(ConnectionTransactionActions.offersCommit(.open, effectiveLevel: .silent))
        #expect(ConnectionTransactionActions.offersCommit(.open, effectiveLevel: .safeModeFull))
        #expect(!ConnectionTransactionActions.offersCommit(.open, effectiveLevel: .readOnly))
        #expect(!ConnectionTransactionActions.offersCommit(.aborted, effectiveLevel: .silent))
    }
}
