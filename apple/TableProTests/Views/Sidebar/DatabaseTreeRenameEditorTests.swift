//
//  DatabaseTreeRenameEditorTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

/// A new folder is named in place right after the tree reloads, before AppKit laid its row out. The editor used to go
/// onto a loose cell AppKit then handed to another row, which showed the field on the wrong row (E2E F27).
@MainActor
struct DatabaseTreeRenameEditorTests {
    private struct Fixture {
        let window: NSWindow
        let outlineView: NSOutlineView
        let coordinator: DatabaseTreeOutlineCoordinator
        let first: TableFolder
        let renamed: TableFolder
    }

    private func makeFixture() throws -> Fixture {
        let scrollView = SidebarOutlineScaffold.makeScrollView(
            outlineView: NSOutlineView(),
            configuration: SidebarOutlineScaffold.Configuration(
                columnIdentifier: "RenameEditorColumn",
                allowsMultipleSelection: true,
                rowSizePreference: .medium
            )
        )
        scrollView.frame = NSRect(x: 0, y: 0, width: 280, height: 400)
        let outlineView = try #require(scrollView.documentView as? NSOutlineView)
        let scope = DatabaseScope(connectionId: UUID(), database: "shop", schema: nil)
        let first = TableFolder(scope: scope, name: "Billing")
        let renamed = TableFolder(scope: scope, name: "New Folder")
        let nodes = [first, renamed].map { folder in
            DatabaseTreeNode(
                id: DatabaseTreeNode.tableFolderId(folder.id),
                kind: .tableFolder(DatabaseTreeFolderRef(folder: folder, members: []))
            )
        }
        let coordinator = DatabaseTreeOutlineCoordinator()
        coordinator.childrenCache = [
            "": nodes,
            CatalogName(nodes[0].id): [],
            CatalogName(nodes[1].id): [],
        ]
        coordinator.nodeCache = [nodes[0].id: nodes[0], nodes[1].id: nodes[1]]
        outlineView.dataSource = coordinator
        outlineView.delegate = coordinator
        coordinator.attach(outlineView: outlineView)
        let window = NSWindow(contentRect: scrollView.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scrollView
        window.orderFront(nil)
        return Fixture(window: window, outlineView: outlineView, coordinator: coordinator, first: first, renamed: renamed)
    }

    private func cell(_ row: Int, in fixture: Fixture) -> DatabaseTreeCellView? {
        fixture.outlineView.view(atColumn: 0, row: row, makeIfNecessary: false) as? DatabaseTreeCellView
    }

    @Test("A rename asked for right after a reload opens on its own row once the row is laid out, with the keyboard")
    func renameAfterReloadLandsOnItsRow() async throws {
        let fixture = try makeFixture()
        defer { fixture.window.orderOut(nil) }

        fixture.outlineView.reloadData()
        fixture.coordinator.beginRename(.folder(fixture.renamed))

        try await waitUntil { self.cell(1, in: fixture)?.isRenaming == true }
        let field = try #require(cell(1, in: fixture)?.editor)
        try await waitUntil { field.currentEditor() != nil && fixture.window.firstResponder === field.currentEditor() }
        #expect(field.stringValue == "New Folder")
        #expect(cell(0, in: fixture)?.isRenaming != true)
    }

    @Test("A rename on a row already on screen opens at once, and Return commits nothing when the name is unchanged")
    func renameOnAMountedRow() async throws {
        let fixture = try makeFixture()
        defer { fixture.window.orderOut(nil) }
        fixture.outlineView.reloadData()
        fixture.window.displayIfNeeded()
        try await waitUntil { self.cell(1, in: fixture) != nil }

        fixture.coordinator.beginRename(.folder(fixture.renamed))

        #expect(cell(1, in: fixture)?.isRenaming == true)
        let editor = try #require(cell(1, in: fixture)?.editor?.currentEditor())
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(fixture.coordinator.renameSession == nil)
        #expect(cell(1, in: fixture)?.isRenaming == false)
    }
}
