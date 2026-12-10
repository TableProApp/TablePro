//
//  DataFileColumnMenuValidationTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTabular
import Testing

@MainActor
struct DataFileColumnMenuValidationTests {
    private let undoManager = UndoManager()

    private func openSplit() async throws -> DataFileSplitViewController {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("DataFileColumnMenuValidationTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent("orders.csv")
        try Data("id,total,note\n1,10, a \n2,20, b \n".utf8).write(to: url)
        let document = DataFileDocument()
        document.controller.undoManager = undoManager
        let kind = try #require(DataFileKind.classify(url))
        document.controller.load(url: url, kind: kind)
        await document.controller.waitForPendingWork()
        #expect(document.controller.isEditable)
        return DataFileSplitViewController(document: document)
    }

    @Test("A header menu item is enabled for the column it was opened on while no cell is selected")
    func headerItemsActOnTheClickedColumn() async throws {
        let split = try await openSplit()
        let controller = split.controller
        #expect(controller.selectedColumnIDs().isEmpty)
        #expect(controller.activeCell() == nil)
        let total = try #require(controller.columnNames.ids.dropFirst().first)
        let items = DataFileColumnMenuBuilder.items(for: total, controller: controller, selectedColumns: [])

        let titles = [
            "Column Statistics…", "Rename Column…", "Split Column…", "Merge Columns…", "Set Cells to Value…",
            "Trim Whitespace", "Replace in Column…", "Delete Column"
        ]
        for title in titles {
            let item = try #require(items.first { $0.title == title }, "no \(title)")
            #expect(split.validateUserInterfaceItem(item), "\(title) is off")
        }
    }

    @Test("Change Case in the header menu is enabled for its column")
    func changeCaseActsOnTheClickedColumn() async throws {
        let split = try await openSplit()
        let controller = split.controller
        let note = try #require(controller.columnNames.ids.last)
        let items = DataFileColumnMenuBuilder.items(for: note, controller: controller, selectedColumns: [])
        let changeCase = try #require(items.first { $0.title == "Change Case" }?.submenu?.items.first)

        #expect(split.validateUserInterfaceItem(changeCase))
    }

    @Test("A command from the menu bar still needs a selection")
    func menuBarItemsNeedASelection() async throws {
        let split = try await openSplit()
        let rename = NSMenuItem(
            title: "Rename Column…",
            action: #selector(DataFileSplitViewController.dataFileRenameColumn(_:)),
            keyEquivalent: ""
        )
        let trim = NSMenuItem(
            title: "Trim Whitespace",
            action: #selector(DataFileSplitViewController.dataFileTrimWhitespace(_:)),
            keyEquivalent: ""
        )

        #expect(!split.validateUserInterfaceItem(rename))
        #expect(!split.validateUserInterfaceItem(trim))
    }
}
