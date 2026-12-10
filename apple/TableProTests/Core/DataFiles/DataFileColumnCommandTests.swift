//
//  DataFileColumnCommandTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTabular
import TableProTabularIO
import TableProTestSupport
import Testing

@MainActor
struct DataFileColumnCommandTests {
    private let undoManager = UndoManager()

    private func loaded(_ text: String) async throws -> DataFileController {
        try await DataFileFixture.open(data: Data(text.utf8), fileExtension: "csv", undoManager: undoManager).0
    }

    @Test("The split preview pads every row to the widest, as the split fills short rows")
    func splitPreviewPads() {
        let rows = DataFileColumnPreview.split(["a b c", "d", "e f"], by: .literal(" "))
        #expect(rows == [["a", "b", "c"], ["d", "", ""], ["e", "f", ""]])
        #expect(DataFileColumnPreview.splitColumnNames(base: "name", count: 2) == ["name 1", "name 2"])
    }

    @Test("A separator is required, and a regular expression has to parse before Split is offered")
    func splitInput() {
        guard case .failure(.emptySeparator) = DataFileColumnPreview.splitSeparator("", isRegularExpression: false) else {
            Issue.record("An empty separator must be refused")
            return
        }
        guard case .failure(.invalidExpression) = DataFileColumnPreview.splitSeparator("(", isRegularExpression: true) else {
            Issue.record("An unbalanced pattern must be refused")
            return
        }
        guard case .success(let separator) = DataFileColumnPreview.splitSeparator("[,;]", isRegularExpression: true) else {
            Issue.record("A valid pattern must split")
            return
        }
        #expect(separator.pieces(of: "a,b;c") == ["a", "b", "c"])
    }

    @Test("The merge preview joins as the merge does: no separator next to an empty side")
    func mergePreview() {
        func row(_ left: String, _ right: String) -> [DataFileColumnSample] {
            [DataFileColumnSample(text: left, isNull: false), DataFileColumnSample(text: right, isNull: false)]
        }
        let merged = DataFileColumnPreview.merge([row("Ada", "Lovelace"), row("Grace", ""), row("", "Turing")], separator: " ")
        #expect(merged == ["Ada Lovelace", "Grace", "Turing"])
        let nullText = [DataFileColumnSample(text: "null", isNull: true), DataFileColumnSample(text: "Ada", isNull: false)]
        #expect(DataFileColumnPreview.merge([nullText], separator: " ") == ["null Ada"])
        #expect(DataFileColumnPreview.split([DataFileColumnSample(text: "null", isNull: true)], by: .literal(" ")) == [[""]])
        #expect(DataFileMergeSeparator.space.text(custom: "x") == " ")
        #expect(DataFileMergeSeparator.none.text(custom: "x") == "")
        #expect(DataFileMergeSeparator.custom.text(custom: " | ") == " | ")
    }

    @Test("The preview reads the same values the split runs on, from the first rows shown")
    func sampleValues() async throws {
        let controller = try await loaded("id,name\n1,Ada Lovelace\n2,Grace Hopper\n3,Alan Turing\n")
        let id = try #require(controller.columnNames.id(forName: "name"))
        let samples = controller.sampleValues(of: [id], limit: 2)
        #expect(samples == [["Ada Lovelace"], ["Grace Hopper"]])
    }

    @Test("Delete Column asks nothing, and Undo brings the column back with its values")
    func deleteColumnUndoes() async throws {
        let controller = try await loaded("id,name,total\n1,Ada,10\n2,Grace,20\n")
        let id = try #require(controller.columnNames.id(forName: "name"))
        controller.deleteColumns([id])
        await controller.waitForPendingWork()
        #expect(controller.columnNames.displayNames == ["id", "total"])
        #expect(undoManager.undoActionName == String(localized: "Delete Column"))
        undoManager.undo()
        await controller.waitForPendingWork()
        #expect(controller.columnNames.displayNames == ["id", "name", "total"])
        let restored = try #require(controller.columnNames.id(forName: "name"))
        #expect(controller.sampleValues(of: [restored], limit: 2) == [["Ada"], ["Grace"]])
    }

    @Test("Show These Rows narrows the grid to the rows with a different field count, and Show All Rows undoes it")
    func raggedRows() async throws {
        let controller = try await loaded("id,name,total\n1,Ada,10\n2,Grace\n3,Alan,8,extra\n4,Edsger,40\n")
        #expect(controller.raggedRowCount == 2)
        #expect(DataFileTopBar.raggedNotice(controller)?.severity == .warning)
        controller.showRaggedRows()
        try await waitUntil { controller.isShowingRaggedRows && controller.visibleRowCount == 2 }
        await controller.waitForPendingWork()
        let id = try #require(controller.columnNames.id(forName: "id"))
        #expect(controller.sampleValues(of: [id], limit: 5) == [["2"], ["3"]])
        #expect(DataFileTopBar.raggedNotice(controller)?.severity == .info)
        controller.showAllRows()
        await controller.waitForPendingWork()
        #expect(!controller.isShowingRaggedRows)
        #expect(controller.visibleRowCount == 4)
    }

    @Test("Show These Rows waits while a mutation runs, so the mutation keeps the window locked")
    func raggedRowsWaitForMutation() async throws {
        let controller = try await loaded("id,name\n1,Ada\n2\n")
        let mutation = controller.beginActivity(title: "Splitting", isMutation: true)
        #expect(DataFileTopBar.raggedNotice(controller)?.actions.isEmpty == true)
        controller.showRaggedRows()
        #expect(controller.isBusy)
        #expect(!controller.isShowingRaggedRows)
        controller.endActivity(mutation)
        #expect(DataFileTopBar.raggedNotice(controller)?.actions.count == 1)

        controller.showRaggedRows()
        let late = controller.beginActivity(title: "Splitting", isMutation: true)
        await controller.waitForPendingWork()
        #expect(controller.isBusy)
        #expect(!controller.isShowingRaggedRows)
        controller.endActivity(late)
    }

    @Test("A reload drops the shown rows and outdates any query started on the old table")
    func reloadDropsShownRows() async throws {
        let (controller, url) = try await DataFileFixture.open(
            data: Data("id,name\n1,Ada\n2\n3,Alan\n".utf8), fileExtension: "csv", undoManager: undoManager
        )
        controller.showRaggedRows()
        try await waitUntil { controller.isShowingRaggedRows }
        await controller.waitForPendingWork()
        let revision = controller.currentQueryRevision
        let kind = try #require(DataFileKind.classify(url))
        controller.load(url: url, kind: kind)
        await controller.waitForPendingWork()
        #expect(!controller.isShowingRaggedRows)
        #expect(controller.currentQueryRevision > revision)
        #expect(!controller.isQueryRunning)
        #expect(controller.visibleRowCount == 3)
    }

    @Test("A dismissed notice stays dismissed; the status bar keeps the count")
    func raggedNoticeDismiss() async throws {
        let controller = try await loaded("id,name\n1,Ada\n2\n")
        let notice = try #require(DataFileTopBar.raggedNotice(controller))
        notice.dismiss?()
        #expect(DataFileTopBar.raggedNotice(controller) == nil)
        #expect(controller.raggedRowCount == 1)
    }

    @Test("An empty file offers Add Row and Add Column…; a file a filter hides offers the way back")
    func emptyStates() async throws {
        let empty = try await loaded("id,name\n")
        let state = StatePaneContent(DataFileContentView.emptyState(for: empty) {})
        #expect(state.kind == .empty)
        #expect(state.title == String(localized: "No Rows"))
        #expect(state.primary?.title == String(localized: "Add Row"))
        #expect(state.secondary.map { $0.title } == [String(localized: "Add Column…")])

        let filled = try await loaded("id,name\n1,Ada\n")
        filled.setQuickSearch("nobody")
        filled.runQuery()
        await filled.waitForPendingWork()
        #expect(StatePaneContent(DataFileContentView.emptyState(for: filled) {}).kind == .filteredEmpty)
    }

    @Test("A share under half a percent reads as under one percent, never 0%")
    func statisticsShare() {
        let locale = Locale(identifier: "en_US")
        #expect(DataFileStatisticsFormat.share(count: 1, total: 240, locale: locale) == "<1%")
        #expect(DataFileStatisticsFormat.share(count: 2, total: 240, locale: locale) == "1%")
        #expect(DataFileStatisticsFormat.share(count: 120, total: 240, locale: locale) == "50%")
        #expect(DataFileStatisticsFormat.share(count: 0, total: 240, locale: locale) == "0%")
    }

    @Test("File Properties says edits are lost only when there are edits")
    func propertiesLead() {
        #expect(DataFilePropertiesSheet.lead(discardsEdits: false) == String(localized: "The file is read again with these settings."))
        #expect(DataFilePropertiesSheet.lead(discardsEdits: true)
            == String(localized: "The file is read again with these settings. Your unsaved changes are discarded."))
    }
}
