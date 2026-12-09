//
//  MultiRowEditStateNullWordTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct MultiRowEditStateNullWordTests {
    private func makeSUT(nonNullable: Set<String> = []) -> MultiRowEditState {
        let sut = MultiRowEditState()
        sut.configure(
            rowIDs: [.existing(0)],
            allRows: [["5", "ann"]],
            columns: ["qty", "name"],
            columnTypes: [.integer(rawType: "INT"), .text(rawType: "VARCHAR(10)")],
            nonNullableColumns: nonNullable
        )
        return sut
    }

    @Test("NULL typed into a number field stages NULL, and into a text field stages the text")
    func nullWordFollowsTheColumn() {
        let sut = makeSUT()
        var sent: [PluginCellValue] = []
        sut.onFieldChanged = { _, value, _ in sent.append(value) }

        sut.updateField(at: 0, value: "null")
        sut.updateField(at: 1, value: "NULL")

        #expect(sent == [.null, .text("NULL")])
    }

    @Test("NULL typed into a NOT NULL number field stages nothing and the field shows its stored value, as a cleared one does")
    func notNullNumberFieldRefusesTheNullWord() {
        let sut = makeSUT(nonNullable: ["qty"])
        var sent: [PluginCellValue] = []
        sut.onFieldChanged = { _, value, _ in sent.append(value) }

        sut.updateField(at: 0, value: "NULL")

        #expect(sent.isEmpty)
        #expect(sut.fields[0].pendingValue == nil)
        #expect(sut.fields[0].hasEdit == false)
    }
}
