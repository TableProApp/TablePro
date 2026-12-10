import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct DiscardDecisionTests {
    private func prompt(changes: Int = 2, blockedBy issue: String? = nil) -> DiscardPrompt {
        DiscardPrompt(subject: "users", changeCount: changes, blockingIssue: issue)
    }

    @Test("Save, Cancel and Don't Save map to the buttons in the order the alert adds them")
    func choicesFollowButtonOrder() {
        #expect(DiscardDecision.choice(for: .alertFirstButtonReturn, canSave: true) == .save)
        #expect(DiscardDecision.choice(for: .alertSecondButtonReturn, canSave: true) == .cancel)
        #expect(DiscardDecision.choice(for: .alertThirdButtonReturn, canSave: true) == .dontSave)
    }

    @Test("With Save blocked the first button cancels and the second discards")
    func blockedChoicesNeverSave() {
        #expect(DiscardDecision.choice(for: .alertFirstButtonReturn, canSave: false) == .cancel)
        #expect(DiscardDecision.choice(for: .alertSecondButtonReturn, canSave: false) == .dontSave)
        #expect(DiscardDecision.choice(for: .alertThirdButtonReturn, canSave: false) == .cancel)
        #expect(DiscardDecision.choice(for: .abort, canSave: false) == .cancel)
    }

    @Test("The alert offers Save on Return, Cancel on Escape and Don't Save on Command-D")
    func alertKeys() {
        let alert = DiscardDecision.makeAlert(prompt())
        #expect(alert.buttons.map(\.title) == ["Save", "Cancel", "Don't Save"])
        #expect(alert.buttons[0].keyEquivalent == "\r")
        #expect(alert.buttons[1].keyEquivalent == "\u{1B}")
        #expect(alert.buttons[2].keyEquivalent == "d")
        #expect(alert.buttons[2].keyEquivalentModifierMask == .command)
        #expect(alert.buttons[2].hasDestructiveAction)
    }

    @Test("A blocked save offers Cancel and Don't Save, and Return picks neither")
    func blockedAlertHasNoReturn() {
        let alert = DiscardDecision.makeAlert(prompt(blockedBy: "Not connected to the database."))
        #expect(alert.buttons.map(\.title) == ["Cancel", "Don't Save"])
        #expect(!alert.buttons.contains { $0.keyEquivalent == "\r" })
        #expect(alert.messageText == "Can't Save Changes to users")
        #expect(alert.informativeText.hasPrefix("Not connected to the database."))
    }

    @Test("The prompt names what it would save and counts the changes")
    func promptText() {
        #expect(prompt(changes: 1).title == "Save Changes to users?")
        #expect(prompt(changes: 1).message == "1 change has not been saved.")
        #expect(prompt(changes: 3).message == "3 changes have not been saved.")
    }

    @Test("The pending summary counts one entry per row and kind")
    func pendingSummary() {
        var pending = PendingChanges()
        pending.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name",
            oldValue: "Alice", newValue: "Bob", originalRow: ["1", "Alice"]
        )
        pending.recordCellChange(
            rowID: .existing(0), columnIndex: 0, columnName: "id",
            oldValue: "1", newValue: "2", originalRow: ["1", "Alice"]
        )
        pending.recordRowDeletion(rowID: .existing(4), originalRow: ["5", "Eve"])
        #expect(pending.summary == PendingChangeSummary(added: 0, edited: 1, deleted: 1))
    }

    @Test("Staged drops and comments are named after the row counts, and a long list is cut")
    func describesStagedObjects() throws {
        let locale = Locale(identifier: "en_US")
        let rows = PendingChangeSummary(added: 0, edited: 2, deleted: 0)
        let objects = StagedObjectNames(truncated: ["logs"], dropped: ["old"], objectChanges: ["drop sales", "comment on v"])
        let text = try #require(PendingChangesDescription.message(rows: rows, objects: objects, locale: locale))
        #expect(text.hasPrefix("6 unsaved changes: 2 edited"))
        #expect(text.contains("delete all rows of logs"))
        #expect(text.contains("drop old"))
        #expect(text.contains("drop sales"))
        #expect(!text.contains("comment on v"))
        #expect(text.contains("1 more"))
        #expect(PendingChangesDescription.message(rows: rows, objects: StagedObjectNames(), locale: locale) == nil)
    }

    @Test("Staging the same change again replaces the older choice and keeps one entry")
    func stagingReplaces() {
        let sales = DatabaseContainerRef.database("sales")
        var staged: [StagedObjectEntry] = []
        staged.stage(.dropContainer(sales, dropsDependentObjects: false))
        staged.stage(.dropContainer(.database("archive"), dropsDependentObjects: false))
        staged.stage(.dropContainer(sales, dropsDependentObjects: true))
        #expect(staged.count == 2)
        #expect(staged.last?.operation == .dropContainer(sales, dropsDependentObjects: true))
    }

    @Test("A comment staged on an object seeds the editor, and going back to the server's comment matches it")
    func stagedCommentSeedsDraft() {
        var draft = ObjectCommentDraft(original: "daily totals", staged: .some("weekly totals"))
        #expect(draft.text == "weekly totals")
        #expect(!draft.hasChanges)
        draft.text = "daily totals"
        #expect(draft.hasChanges)
        #expect(draft.matchesServer)

        let removal = ObjectCommentDraft(original: "daily totals", staged: .some(nil))
        #expect(removal.text.isEmpty)
        #expect(removal.removesComment)
    }
}
