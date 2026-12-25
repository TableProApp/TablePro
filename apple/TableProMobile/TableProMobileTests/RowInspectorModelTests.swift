import SwiftUI
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
struct RowInspectorModelTests {
    private static let columns = [
        ColumnInfo(name: "id", typeName: "INT", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
        ColumnInfo(name: "name", typeName: "VARCHAR(64)", ordinalPosition: 1)
    ]

    private func page(_ names: [String]) -> RowWindow {
        var window = RowWindow()
        load(names, into: &window)
        return window
    }

    private func load(_ names: [String], into window: inout RowWindow) {
        window.clear()
        window.append(contentsOf: names.map { Row(cells: [.text($0), .text($0)]) })
    }

    private func detail(of window: RowWindow) -> (Int) -> RowDetailViewModel {
        { RowDetailViewModel(columns: Self.columns, rows: window.rows, initialIndex: $0, columnDetails: Self.columns) }
    }

    private func place(_ name: String, in window: RowWindow) -> Int? {
        window.rows.firstIndex { $0.legacyValues[0] == name }
    }

    private func follow(_ window: RowWindow, on model: RowInspectorModel) {
        model.follow(
            window,
            indexOfRow: { place($0.currentRow.first.flatMap { $0 } ?? "", in: window) },
            makeDetail: detail(of: window)
        )
    }

    private func editName(_ text: String, on model: RowInspectorModel) {
        model.detail?.startEditing()
        model.detail?.setEditedValue(text, at: 1)
    }

    @Test("A tap opens the row and marks it in the grid, and Next Row moves the mark")
    func opensAndMarksTheRow() {
        let window = page(["a", "b", "c"])
        let model = RowInspectorModel()
        #expect(model.openIndex(in: window) == nil)

        model.open(1, of: window, makeDetail: detail(of: window))

        #expect(model.isOpen)
        #expect(model.openIndex(in: window) == 1)
        model.detail?.goToNextRow()
        #expect(model.openIndex(in: window) == 2)
    }

    @Test("Another row of the same page shows in the same detail, so its loaded values stay")
    func anotherRowKeepsTheDetail() {
        let window = page(["a", "b"])
        let model = RowInspectorModel()
        model.open(0, of: window, makeDetail: detail(of: window))
        let first = model.detail

        model.open(1, of: window, makeDetail: detail(of: window))

        #expect(model.detail === first)
        #expect(model.detail?.currentRow == ["b", "b"])
    }

    @Test("A row with unsaved edits stays until the person discards them")
    func unsavedEditAsksFirst() {
        let window = page(["a", "b"])
        let model = RowInspectorModel()
        model.open(0, of: window, makeDetail: detail(of: window))
        editName("edited", on: model)

        model.open(1, of: window, makeDetail: detail(of: window))

        #expect(model.isAskingToDiscard)
        #expect(model.openIndex(in: window) == 0)
        #expect(model.detail?.editedValues == ["a", "edited"])

        // The dialog lowers its flag before it runs the button.
        model.isAskingToDiscard = false
        model.discardAndOpenRequested(in: window, makeDetail: detail(of: window))

        #expect(model.openIndex(in: window) == 1)
        #expect(!model.isEditing)
    }

    @Test("Discarding for a row whose page was replaced meanwhile opens no other row in its place")
    func discardAfterTheRequestedPageLeft() {
        var window = page(["a", "b"])
        let model = RowInspectorModel()
        model.open(0, of: window, makeDetail: detail(of: window))
        editName("edited", on: model)
        model.open(1, of: window, makeDetail: detail(of: window))
        load(["x", "y"], into: &window)

        model.discardAndOpenRequested(in: window, makeDetail: detail(of: window))

        #expect(!model.isEditing)
        #expect(model.detail?.currentRow == ["a", "a"])
    }

    @Test("A row being edited without a change gives way to the next one")
    func untouchedEditGivesWay() {
        let window = page(["a", "b"])
        let model = RowInspectorModel()
        model.open(0, of: window, makeDetail: detail(of: window))
        model.detail?.startEditing()

        model.open(1, of: window, makeDetail: detail(of: window))

        #expect(!model.isAskingToDiscard)
        #expect(!model.isEditing)
        #expect(model.openIndex(in: window) == 1)
    }

    @Test("Closing keeps a row with unsaved edits, so a resize that hides its column loses nothing")
    func closeKeepsUnsavedEdits() {
        let window = page(["a"])
        let model = RowInspectorModel()
        model.open(0, of: window, makeDetail: detail(of: window))
        editName("edited", on: model)

        model.close()
        model.forgetClosedRow()

        #expect(model.isOpen)
        #expect(model.detail?.editedValues == ["a", "edited"])

        model.detail?.cancelEditing()
        model.close()
        #expect(model.detail != nil, "the column slides away with the row still in it")
        model.forgetClosedRow()

        #expect(!model.isOpen)
        #expect(model.detail == nil)
    }

    @Test("A reload that moves the open row keeps it open with its new values")
    func followsTheRowToItsNewPlace() {
        var window = page(["a", "b", "c"])
        let model = RowInspectorModel()
        model.open(0, of: window, makeDetail: detail(of: window))
        load(["c", "b", "a"], into: &window)
        #expect(model.openIndex(in: window) == nil, "the place on the old page says nothing about the new one")

        follow(window, on: model)

        #expect(model.openIndex(in: window) == 2)
        #expect(model.detail?.currentRow == ["a", "a"])
    }

    @Test("A page without the open row closes it, and an edit in progress keeps it")
    func pageWithoutTheRow() {
        var window = page(["a", "b"])
        let editing = RowInspectorModel()
        editing.open(0, of: window, makeDetail: detail(of: window))
        editName("edited", on: editing)
        let reading = RowInspectorModel()
        reading.open(0, of: window, makeDetail: detail(of: window))
        load(["c"], into: &window)

        follow(window, on: editing)
        follow(window, on: reading)

        #expect(editing.isOpen)
        #expect(editing.detail?.editedValues == ["a", "edited"])
        #expect(!reading.isOpen)
    }

    @Test("A page trimmed from its head still marks the row, until the row itself is gone")
    func trimmedPageMovesTheMark() {
        var window = page(["a", "b", "c"])
        let model = RowInspectorModel()
        model.open(2, of: window, makeDetail: detail(of: window))

        window.shrink(to: 2)
        #expect(model.openIndex(in: window) == 1)

        model.open(0, of: window, makeDetail: detail(of: window))
        #expect(model.detail?.currentRow == ["b", "b"])
        window.shrink(to: 1)
        #expect(model.openIndex(in: window) == nil)
    }

    @Test("The row opens beside the grid only where both fit at the current text size", arguments: [
        (width: CGFloat(1_000), widthClass: UserInterfaceSizeClass.regular, textSize: DynamicTypeSize.large, fits: true),
        (width: 560, widthClass: .regular, textSize: .xxxLarge, fits: true),
        (width: 514, widthClass: .regular, textSize: .large, fits: false),
        (width: 1_000, widthClass: .regular, textSize: .accessibility1, fits: false),
        (width: 1_000, widthClass: .compact, textSize: .large, fits: false)
    ])
    func placeFollowsWidthAndTextSize(
        width: CGFloat, widthClass: UserInterfaceSizeClass, textSize: DynamicTypeSize, fits: Bool
    ) {
        #expect(RowInspectorModel.hasRoom(width: width, widthClass: widthClass, textSize: textSize) == fits)
    }

    @Test("A tapped row keeps its way of opening while another screen covers the rows")
    func placeSettlesWhileRowsShow() {
        let model = RowInspectorModel()
        model.noteRows(onScreen: true)
        #expect(!model.opensBeside)

        model.noteRows(onScreen: false)
        model.noteRoom(true)
        #expect(!model.opensBeside)

        model.noteRows(onScreen: true)
        #expect(model.opensBeside)
        model.noteRoom(false)
        #expect(!model.opensBeside)
    }

    @Test("Delete Row acts on the open row, and not on one being edited")
    func deletesTheOpenRow() {
        let window = page(["a", "b"])
        let model = RowInspectorModel()
        #expect(model.deletableIndex(in: window) == nil)

        model.open(1, of: window, makeDetail: detail(of: window))
        #expect(model.deletableIndex(in: window) == 1)

        model.detail?.startEditing()
        #expect(model.deletableIndex(in: window) == nil)
    }
}
