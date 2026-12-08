import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct ValueEditSessionTests {
    private final class Stager {
        var result: ValueStageResult = .staged
        private(set) var staged: [String] = []

        func stage(_ text: String) -> ValueStageResult {
            staged.append(text)
            return result
        }
    }

    private static let rows = TableRows.from(
        queryRows: [[.text("1"), .text("ann")], [.text("2"), .text("bob")], [.text("3"), .text("ann")]],
        columns: ["id", "name"],
        columnTypes: [.text(rawType: "TEXT"), .text(rawType: "TEXT")]
    )

    @Test("Typing stages nothing; commit stages the draft once and the window is no longer edited")
    func typingWaitsForCommit() {
        let stager = Stager()
        let session = ValueEditSession(value: "ann", format: .text, stage: stager.stage)

        session.draft = "a"
        session.draft = "an"
        session.draft = "anne"
        #expect(stager.staged.isEmpty)
        #expect(session.isEdited)

        #expect(session.commit() == .staged)
        #expect(stager.staged == ["anne"])
        #expect(!session.isEdited)
        #expect(session.commit() == .staged)
        #expect(stager.staged == ["anne"])
    }

    @Test("Cancel drops the draft back to what was last staged")
    func cancelDropsTheDraft() {
        let session = ValueEditSession(value: "ann", format: .text, stage: Stager().stage)
        session.draft = "anne"
        session.cancel()
        #expect(session.draft == "ann")
        #expect(!session.isEdited)
    }

    @Test("A window opened on a popover's unstaged edit starts edited")
    func openingOnAnUnstagedEditIsEdited() {
        let session = ValueEditSession(value: #"{"a":1}"#, draft: "{\n  \"a\": 2\n}", format: .json, stage: Stager().stage)
        #expect(session.isEdited)
    }

    @Test("JSON compares by content, so a layout change alone is no edit")
    func jsonLayoutIsNoEdit() {
        let session = ValueEditSession(value: #"{"a":1}"#, format: .json, stage: Stager().stage)
        session.draft = "{\n  \"a\" : 1\n}"
        #expect(!session.isEdited)
        session.draft = "{\"a\": "
        #expect(session.holdsInvalidJSON)
        session.draft = ""
        #expect(!session.holdsInvalidJSON)
    }

    @Test("A refused value keeps the draft; a gone row keeps the draft and stops staging")
    func refusedAndGone() {
        let stager = Stager()
        let session = ValueEditSession(value: "ann", format: .text, stage: stager.stage)
        session.draft = "anne"

        stager.result = .refused
        #expect(session.commit() == .refused)
        #expect(session.isEdited)
        #expect(!session.isRowGone)

        stager.result = .rowGone
        #expect(session.commit() == .rowGone)
        #expect(session.isRowGone)
        #expect(!session.canCommit)
        #expect(session.draft == "anne")
        #expect(session.commit() == .rowGone)
        #expect(stager.staged.count == 2)
    }

    @Test("Retargeting an untouched window shows the row's current value; an edited one keeps its text")
    func retargetFollowsTheRowValue() {
        let session = ValueEditSession(value: "ann", format: .text, stage: Stager().stage)
        session.rowWentAway()
        session.retarget(to: Stager().stage, value: "anna")
        #expect(!session.isRowGone)
        #expect(session.draft == "anna")
        #expect(!session.isEdited)

        session.draft = "annabel"
        session.retarget(to: Stager().stage, value: "ann")
        #expect(session.draft == "annabel")
        #expect(session.isEdited)
    }

    @Test("A read-only window never reads as edited")
    func readOnlyIsNeverEdited() {
        let session = ValueEditSession(value: "ann", format: .text, stage: nil)
        session.draft = "x"
        #expect(!session.isEditable)
        #expect(!session.isEdited)
    }

    @Test("The locator finds a keyed record under another id, and reports it gone once no row has its key")
    func locatorFollowsTheKey() {
        let values: ContiguousArray<PluginCellValue> = [.text("2"), .text("bob")]
        #expect(ValueEditRowLocator.locate(rowID: .existing(1), values: values, in: Self.rows, keyColumns: [0]) == .unchanged)

        let edited: ContiguousArray<PluginCellValue> = [.text("2"), .text("rob")]
        guard case .moved(let row) = ValueEditRowLocator.locate(
            rowID: .existing(0),
            values: edited,
            in: Self.rows,
            keyColumns: [0]
        ) else {
            Issue.record("A row with the key must be found")
            return
        }
        #expect(row.id == .existing(1))

        let missing: ContiguousArray<PluginCellValue> = [.text("9"), .text("zed")]
        #expect(ValueEditRowLocator.locate(rowID: .existing(1), values: missing, in: Self.rows, keyColumns: [0]) == .gone)
    }

    @Test("Without a key only one row holding every value it was read with is the same record")
    func locatorWithoutAKeyNeedsOneExactMatch() {
        let bob: ContiguousArray<PluginCellValue> = [.text("2"), .text("bob")]
        guard case .moved(let row) = ValueEditRowLocator.locate(
            rowID: .existing(0),
            values: bob,
            in: Self.rows,
            keyColumns: []
        ) else {
            Issue.record("The one row holding those values must be found")
            return
        }
        #expect(row.id == .existing(1))

        let duplicated = TableRows.from(
            queryRows: [[.text("ann")], [.text("ann")]],
            columns: ["name"],
            columnTypes: [.text(rawType: "TEXT")]
        )
        let ann: ContiguousArray<PluginCellValue> = [.text("ann")]
        #expect(ValueEditRowLocator.locate(rowID: .existing(5), values: ann, in: duplicated, keyColumns: []) == .gone)
        #expect(ValueEditRowLocator.locate(rowID: .existing(0), values: ann, in: duplicated, keyColumns: []) == .gone)
        #expect(ValueEditRowLocator.locate(rowID: .existing(1), values: bob, in: Self.rows, keyColumns: []) == .unchanged)
    }
}
