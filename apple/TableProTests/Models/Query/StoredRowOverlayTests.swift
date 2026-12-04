//
//  StoredRowOverlayTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// The display delta composited over the core store: edits on stored rows, inserted rows, and deletes.
struct StoredRowOverlayTests {
    @Test func editOverridesStoreAndClearFallsBack() {
        var overlay = StoredRowOverlay()
        let id = RowID.existing(3)
        #expect(overlay.editedValue(id, column: 0) == nil)

        overlay.setEdit(id, column: 0, value: .text("new"))
        overlay.setEdit(id, column: 1, value: .null)
        #expect(overlay.editedValue(id, column: 0) == .text("new"))
        #expect(overlay.editedValue(id, column: 1) == .null)
        #expect(!overlay.isEmpty)

        overlay.clearEdit(id, column: 0)
        #expect(overlay.editedValue(id, column: 0) == nil)
        #expect(overlay.editedValue(id, column: 1) == .null)

        overlay.clearEdit(id, column: 1)
        #expect(overlay.editedValue(id, column: 1) == nil)
        #expect(overlay.isEmpty)
    }

    @Test func insertedAppendReadsByOffsetAndID() {
        var overlay = StoredRowOverlay()
        let first = RowID.inserted(UUID())
        let second = RowID.inserted(UUID())
        overlay.appendInserted(id: first, values: ContiguousArray([.text("a"), .null]))
        overlay.appendInserted(id: second, values: ContiguousArray([.text("b"), .text("c")]))
        overlay.appendInserted(id: first, values: ContiguousArray([.text("dupe")]))

        #expect(overlay.insertedCount == 2)
        #expect(overlay.insertedRow(at: 0)?.id == first)
        #expect(overlay.insertedRow(at: 1)?.id == second)
        #expect(overlay.insertedRow(at: 2) == nil)
        #expect(overlay.insertedRow(withID: second)?.values == ContiguousArray([.text("b"), .text("c")]))
    }

    @Test func editInsertedMutatesValuesInPlace() {
        var overlay = StoredRowOverlay()
        let id = RowID.inserted(UUID())
        overlay.appendInserted(id: id, values: ContiguousArray([.text("a"), .text("b")]))
        overlay.editInserted(id, column: 1, value: .text("B"))
        overlay.editInserted(id, column: 9, value: .text("ignored"))
        #expect(overlay.insertedRow(withID: id)?.values == ContiguousArray([.text("a"), .text("B")]))
    }

    @Test func removeThenInsertAtOffsetRestoresOrder() {
        var overlay = StoredRowOverlay()
        let a = RowID.inserted(UUID())
        let b = RowID.inserted(UUID())
        let c = RowID.inserted(UUID())
        overlay.appendInserted(id: a, values: ContiguousArray([.text("a")]))
        overlay.appendInserted(id: b, values: ContiguousArray([.text("b")]))
        overlay.appendInserted(id: c, values: ContiguousArray([.text("c")]))

        let index = overlay.removeInserted(b)
        #expect(index == 1)
        #expect(overlay.insertedCount == 2)

        overlay.insertInserted(id: b, values: ContiguousArray([.text("b")]), at: index ?? 0)
        #expect([0, 1, 2].compactMap { overlay.insertedRow(at: $0)?.id } == [a, b, c])
    }

    @Test func maskValuesMasksEditsAndInsertedRowsForGivenColumns() {
        var overlay = StoredRowOverlay()
        let stored = RowID.existing(2)
        let inserted = RowID.inserted(UUID())
        overlay.setEdit(stored, column: 0, value: .text("keep"))
        overlay.setEdit(stored, column: 1, value: .text("hide"))
        overlay.appendInserted(id: inserted, values: ContiguousArray([.text("keep"), .text("hide")]))

        overlay.maskValues(columns: [1]) { _, _ in .text("•••") }

        #expect(overlay.editedValue(stored, column: 0) == .text("keep"))
        #expect(overlay.editedValue(stored, column: 1) == .text("•••"))
        #expect(overlay.insertedRow(withID: inserted)?.values == ContiguousArray([.text("keep"), .text("•••")]))
    }

    @Test func maskValuesWithNoColumnsLeavesOverlayUntouched() {
        var overlay = StoredRowOverlay()
        let stored = RowID.existing(1)
        overlay.setEdit(stored, column: 0, value: .text("v"))
        overlay.maskValues(columns: []) { _, _ in .null }
        #expect(overlay.editedValue(stored, column: 0) == .text("v"))
    }

    @Test func insertedLookupByIDStaysCorrectAfterReindex() {
        var overlay = StoredRowOverlay()
        let a = RowID.inserted(UUID())
        let b = RowID.inserted(UUID())
        let c = RowID.inserted(UUID())
        overlay.appendInserted(id: a, values: ContiguousArray([.text("a")]))
        overlay.appendInserted(id: b, values: ContiguousArray([.text("b")]))
        overlay.appendInserted(id: c, values: ContiguousArray([.text("c")]))

        overlay.removeInserted(b)
        #expect(overlay.insertedRow(withID: b) == nil)
        #expect(overlay.insertedRow(withID: a)?.values == ContiguousArray([.text("a")]))
        #expect(overlay.insertedRow(withID: c)?.values == ContiguousArray([.text("c")]))

        overlay.insertInserted(id: b, values: ContiguousArray([.text("b")]), at: 1)
        #expect(overlay.insertedRow(withID: b)?.values == ContiguousArray([.text("b")]))
        #expect(overlay.insertedRow(withID: c)?.values == ContiguousArray([.text("c")]))

        overlay.editInserted(c, column: 0, value: .text("C"))
        #expect(overlay.insertedRow(withID: c)?.values == ContiguousArray([.text("C")]))
    }

    @Test func deleteAndRestore() {
        var overlay = StoredRowOverlay()
        let x = RowID.existing(1)
        let y = RowID.existing(2)
        overlay.markDeleted([x, y])
        #expect(overlay.isDeleted(x))
        #expect(overlay.isDeleted(y))

        overlay.restore(x)
        #expect(!overlay.isDeleted(x))
        #expect(overlay.isDeleted(y))
    }

    @Test func removeRowClearsEveryTrace() {
        var overlay = StoredRowOverlay()
        let stored = RowID.existing(5)
        let newRow = RowID.inserted(UUID())
        overlay.setEdit(stored, column: 0, value: .text("e"))
        overlay.markDeleted([stored])
        overlay.appendInserted(id: newRow, values: ContiguousArray([.text("n")]))

        overlay.removeRow(stored)
        overlay.removeRow(newRow)
        #expect(overlay.editedValue(stored, column: 0) == nil)
        #expect(!overlay.isDeleted(stored))
        #expect(overlay.insertedRow(withID: newRow) == nil)
        #expect(overlay.isEmpty)
    }
}
