//
//  DataGridTypedPopoverCloseTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProPluginKit
import Testing

// HIG Popovers: "Always save work when automatically closing a nonmodal popover." Only Cancel and Escape drop it.
@MainActor
struct DataGridTypedPopoverCloseTests {
    private static let values = TableRows.from(
        queryRows: [[.text("1"), .text(#"{"a":[1,2]}"#), .bytes(Data("AB".utf8))]],
        columns: ["id", "body", "raw"],
        columnTypes: [.integer(rawType: "INT"), .json(rawType: "JSON"), .blob(rawType: "BLOB")]
    )

    private let json = GridCoord(row: 0, displayColumn: 1)
    private let blob = GridCoord(row: 0, displayColumn: 2)

    private func open(_ coord: GridCoord, in grid: EditingGrid) throws -> (NSPopover, ValueEditSession) {
        grid.controller.openValueEditor(at: coord)
        let state = grid.controller.editingState
        let popover = try #require(state.typedPopover)
        let session = try #require(state.typedPopoverSession)
        return (popover, session)
    }

    // What AppKit sends when a click outside closes a semitransient popover.
    private func clickOutside(_ popover: NSPopover, in grid: EditingGrid) -> Bool {
        let observer = grid.controller.editingState.typedPopoverObserver
        guard observer.popoverShouldClose(popover) else { return false }
        observer.popoverWillClose(Notification(name: NSPopover.willCloseNotification, object: popover))
        observer.popoverDidClose(Notification(name: NSPopover.didCloseNotification, object: popover))
        return true
    }

    private func committedText(_ grid: EditingGrid) -> [String?] {
        grid.owner.committedValues.map { $0.asText }
    }

    @Test("A click outside the JSON popover stages what was typed")
    func outsideClickStagesJSON() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (popover, session) = try open(json, in: grid)

        session.draft = "{\n  \"a\": [1, 2, 3]\n}"
        #expect(clickOutside(popover, in: grid))

        let staged = try #require(committedText(grid).first ?? nil)
        #expect(JsonReindenter.normalize(staged) == JsonReindenter.normalize(#"{"a":[1,2,3]}"#))
        #expect(grid.controller.editingState.typedPopover == nil)
    }

    @Test("Cancel drops the edit, and a close with nothing typed stages nothing")
    func cancelDropsTheEdit() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (popover, session) = try open(json, in: grid)
        session.draft = #"{"a":[9]}"#
        session.cancel()
        #expect(clickOutside(popover, in: grid))

        let (untouched, _) = try open(json, in: grid)
        #expect(clickOutside(untouched, in: grid))

        #expect(grid.owner.commits.isEmpty)
    }

    @Test("JSON that does not parse keeps the popover open and says why")
    func invalidJSONRefusesTheClose() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (popover, session) = try open(json, in: grid)

        session.draft = #"{"a":"#
        #expect(!clickOutside(popover, in: grid))

        #expect(session.refusedClose)
        #expect(grid.controller.editingState.typedPopover === popover)
        #expect(grid.owner.commits.isEmpty)
    }

    @Test("Closed by the grid over JSON that does not parse, the text moves to the value window")
    func invalidJSONSpillsIntoTheWindow() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (_, session) = try open(json, in: grid)
        session.draft = #"{"a":"#

        grid.controller.closeTypedPopover()
        defer { grid.controller.closePoppedOutEditor() }

        #expect(grid.owner.commits.isEmpty)
        #expect(grid.controller.editingState.poppedOutSession?.draft == #"{"a":"#)
        #expect(grid.model.holdsUnstagedDraft)
    }

    @Test("A reload that puts another record under the cell stages nothing there; JSON moves to the value window")
    func reloadNeverStagesOntoAnotherRecord() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (_, session) = try open(json, in: grid)
        session.draft = #"{"a":[7]}"#

        grid.owner.tableRows = TableRows.from(
            queryRows: [[.text("2"), .text(#"{"b":1}"#), .bytes(Data("CD".utf8))]],
            columns: ["id", "body", "raw"],
            columnTypes: [.integer(rawType: "INT"), .json(rawType: "JSON"), .blob(rawType: "BLOB")]
        )
        grid.model.reloadRows()
        defer { grid.controller.closePoppedOutEditor() }

        #expect(grid.controller.editingState.typedPopover == nil)
        #expect(grid.owner.commits.isEmpty)
        #expect(grid.controller.editingState.poppedOutSession?.draft == #"{"a":[7]}"#)
    }

    @Test("Save and reload stage an open popover's edit first")
    func commitCellEditingStagesTheDraft() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (_, session) = try open(json, in: grid)
        session.draft = #"{"b":1}"#

        _ = grid.controller.commitCellEditing()

        #expect(committedText(grid).count == 1)
    }

    @Test("A click outside the hex editor stages the bytes; hex that does not parse keeps it open")
    func outsideClickStagesBytes() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (popover, session) = try open(blob, in: grid)

        session.draft = "zz"
        #expect(!clickOutside(popover, in: grid))
        #expect(grid.model.holdsRefusedDraft)
        session.draft = "41 42 43"
        #expect(clickOutside(popover, in: grid))

        #expect(grid.owner.committedValues == [.bytes(Data("ABC".utf8))])
    }

    @Test("An open array or vector editor holds a draft only once its value changed")
    func ownDraftFollowsTheEdit() {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        #expect(!grid.model.holdsRefusedDraft)
        grid.controller.editingState.typedPopoverHoldsOwnDraft = true
        #expect(grid.model.holdsRefusedDraft)
        #expect(grid.model.holdsUnstagedDraft)
    }

    @Test("Escape and Command-Period are Cancel; a click or another key is not")
    func cancelEvents() throws {
        func key(_ characters: String, _ flags: NSEvent.ModifierFlags = []) -> NSEvent? {
            NSEvent.keyEvent(
                with: .keyDown,
                location: .zero,
                modifierFlags: flags,
                timestamp: 0,
                windowNumber: 0,
                context: nil,
                characters: characters,
                charactersIgnoringModifiers: characters,
                isARepeat: false,
                keyCode: 0
            )
        }
        let click = NSEvent.mouseEvent(
            with: .leftMouseDown,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: 0,
            context: nil,
            eventNumber: 0,
            clickCount: 1,
            pressure: 1
        )

        #expect(DataGridViewController.isCancelEvent(key("\u{1B}")))
        #expect(DataGridViewController.isCancelEvent(key(".", .command)))
        #expect(!DataGridViewController.isCancelEvent(key("\r")))
        #expect(!DataGridViewController.isCancelEvent(key(".")))
        #expect(!DataGridViewController.isCancelEvent(click))
        #expect(!DataGridViewController.isCancelEvent(nil))
    }

    // MARK: - Set

    private func setGrid(_ value: PluginCellValue) -> EditingGrid {
        EditingGrid(rows: TableRows.from(
            queryRows: [[.text("1"), value]],
            columns: ["id", "flags"],
            columnTypes: [.integer(rawType: "INT"), .set(rawType: "SET('a','b','c')", values: ["a", "b", "c"])],
            columnEnumValues: ["flags": ["a", "b", "c"]]
        ))
    }

    @Test("A set opens one popover that takes several picks and stages them as one edit")
    func setTakesSeveralPicksInOneOpening() throws {
        let grid = setGrid(.text("a"))
        defer { grid.tearDown() }
        let (popover, session) = try open(GridCoord(row: 0, displayColumn: 1), in: grid)

        session.draft = "a,b"
        session.draft = "a,b,c"
        #expect(grid.owner.commits.isEmpty)
        #expect(clickOutside(popover, in: grid))

        #expect(committedText(grid) == ["a,b,c"])
    }

    @Test("Closing the set popover over a NULL nobody touched keeps it NULL")
    func untouchedNullSetStaysNull() throws {
        let grid = setGrid(.null)
        defer { grid.tearDown() }
        let (popover, _) = try open(GridCoord(row: 0, displayColumn: 1), in: grid)

        #expect(clickOutside(popover, in: grid))

        #expect(grid.owner.commits.isEmpty)
    }

    // MARK: - Detach

    @Test("Dragging the JSON popover off its cell moves the draft into the JSON window, which stages it on close")
    func detachMovesTheDraftIntoTheWindow() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (popover, session) = try open(json, in: grid)
        let observer = grid.controller.editingState.typedPopoverObserver
        session.draft = #"{"a":[1,2,3,4]}"#

        #expect(observer.popoverShouldDetach(popover))
        let window = try #require(observer.detachableWindow(for: popover))
        defer { window.close() }
        #expect(window.title == "body")
        #expect(!session.isEdited)
        #expect(grid.controller.editingState.poppedOutSession?.draft == #"{"a":[1,2,3,4]}"#)

        observer.popoverDidClose(Notification(name: NSPopover.didCloseNotification, object: popover))
        #expect(grid.owner.commits.isEmpty)
        #expect(window.isVisible)

        window.performClose(nil)
        let staged = try #require(committedText(grid).first ?? nil)
        #expect(JsonReindenter.normalize(staged) == JsonReindenter.normalize(#"{"a":[1,2,3,4]}"#))
    }

    @Test("Bytes that are not a picture have no window to detach into")
    func hexHasNoWindow() throws {
        let grid = EditingGrid(rows: Self.values)
        defer { grid.tearDown() }
        let (popover, _) = try open(blob, in: grid)
        #expect(!grid.controller.editingState.typedPopoverObserver.popoverShouldDetach(popover))
    }
}
