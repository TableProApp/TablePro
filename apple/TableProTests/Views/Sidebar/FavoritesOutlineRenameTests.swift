//
//  FavoritesOutlineRenameTests.swift
//  TableProTests
//

import AppKit
import Combine
import SwiftUI
import TableProTestSupport
import Testing

@testable import TablePro

@MainActor
private final class OutlineModel: ObservableObject {
    @Published var folders: [SQLFavoriteFolder] = []
    @Published var favorites: [SQLFavorite] = []
    @Published var renamingFolderId: UUID?
    var commits: [(folderId: UUID, name: String)] = []
    var cancels: [UUID] = []
    // Each row the outline asked for, which tells a test the outline took an update.
    var rowsBuilt = 0
}

// As the Favorites tab hosts the list: the empty state until something is saved, then the outline, with the view
// model's rename request and its commit and cancel.
private struct OutlineHarness: View {
    @ObservedObject var model: OutlineModel
    let connectionId: UUID

    var body: some View {
        if model.folders.isEmpty && model.favorites.isEmpty {
            Text("No Favorites")
        } else {
            FavoritesOutlineView(
                input: FavoritesOutlineInput(
                    connectionId: connectionId,
                    activeDatabase: nil,
                    databaseGroups: [],
                    databaseEntityName: "Database",
                    databaseEntityNamePlural: "Databases",
                    isNarrowingDatabases: false,
                    tables: [],
                    queryNodes: FavoritesTreeBuilder.build(folders: model.folders, favorites: model.favorites),
                    teamSections: [],
                    renamingFolderId: model.renamingFolderId,
                    allFolders: model.folders,
                    teamLibraryTeams: [],
                    hasTeamLibraryConflicts: false
                ),
                selection: .constant(nil),
                rowSizePreference: .matchSystem,
                actions: FavoritesOutlineActions(
                    primaryAction: { _ in },
                    deleteSelection: { _ in },
                    commitRename: { folder, name in
                        model.commits.append((folder.id, name))
                        if model.renamingFolderId == folder.id {
                            model.renamingFolderId = nil
                        }
                    },
                    cancelRename: { folderId in
                        model.cancels.append(folderId)
                        if model.renamingFolderId == folderId {
                            model.renamingFolderId = nil
                        }
                    },
                    performMenuCommand: { _ in }
                ),
                row: { node in
                    let _ = model.rowsBuilt += 1
                    Text(node.id)
                }
            )
        }
    }
}

@MainActor
private final class OutlineWindow {
    let model = OutlineModel()
    let window: NSWindow

    init() {
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 420),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: OutlineHarness(model: model, connectionId: UUID()))
        window.orderFront(nil)
    }

    func close() {
        window.orderOut(nil)
    }

    // The rename field on screen, if any.
    var field: NSTextField? {
        Self.fields(in: window.contentView).first { !$0.isHiddenOrHasHiddenAncestor }
    }

    // The field shows the edit and holds the keyboard.
    var isEditing: Bool {
        guard let field, let editor = field.currentEditor() else { return false }
        return window.firstResponder === editor
    }

    func waitForUpdate(_ change: () -> Void) async throws {
        let before = model.rowsBuilt
        change()
        try await waitUntil { self.model.rowsBuilt > before }
    }

    private static func fields(in view: NSView?) -> [NSTextField] {
        guard let view else { return [] }
        let own = (view as? NSTextField).flatMap {
            $0.accessibilityIdentifier() == "favorites-rename-field" ? [$0] : nil
        } ?? []
        return own + view.subviews.flatMap { fields(in: $0) }
    }
}

@MainActor
struct FavoritesOutlineRenameTests {
    // E2E F27: the first folder's row and its rename request reach a new outline in one pass, before AppKit laid the
    // row out. The editor used to go onto a loose cell AppKit then gave another row.
    @Test("A new folder starts its rename, and the rename survives a pass that changes no row")
    func newFolderStartsRenameAndSurvivesAPass() async throws {
        let outline = OutlineWindow()
        defer { outline.close() }
        let folder = SQLFavoriteFolder(name: "New Folder")
        outline.model.renamingFolderId = folder.id
        outline.model.folders = [folder]

        try await waitUntil { outline.isEditing }
        #expect(outline.field?.stringValue == "New Folder")

        try await outline.waitForUpdate {
            outline.model.folders = [folder]
        }

        #expect(outline.isEditing)
        #expect(outline.field?.stringValue == "New Folder")
        #expect(outline.model.commits.isEmpty)
        #expect(outline.model.cancels.isEmpty)
        #expect(outline.model.renamingFolderId == folder.id)
    }

    @Test("A rename survives a pull of an unrelated record, keeps what was typed, and Return commits it")
    func renameSurvivesAnUnrelatedPull() async throws {
        let outline = OutlineWindow()
        defer { outline.close() }
        let folder = SQLFavoriteFolder(name: "Folder")
        try await outline.waitForUpdate {
            outline.model.folders = [folder]
        }
        outline.model.renamingFolderId = folder.id
        try await waitUntil { outline.isEditing }
        let typing = try #require(outline.field?.currentEditor() as? NSTextView)
        typing.insertText("Reports", replacementRange: typing.selectedRange())

        try await outline.waitForUpdate {
            outline.model.favorites = [SQLFavorite(name: "Pulled", query: "SELECT 1")]
        }
        try await waitUntil { outline.isEditing }

        #expect(outline.field?.stringValue == "Reports")
        #expect(outline.model.commits.isEmpty)
        #expect(outline.model.cancels.isEmpty)
        #expect(outline.model.renamingFolderId == folder.id)

        let editor = try #require(outline.field?.currentEditor())
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))

        #expect(outline.model.commits.map { $0.name } == ["Reports"])
        #expect(outline.model.commits.map { $0.folderId } == [folder.id])
    }

    @Test("A reload keeps the caret where it was, so the next keystroke goes into the middle of the name")
    func reloadKeepsTheCaret() async throws {
        let outline = OutlineWindow()
        defer { outline.close() }
        let folder = SQLFavoriteFolder(name: "Folder")
        try await outline.waitForUpdate {
            outline.model.folders = [folder]
        }
        outline.model.renamingFolderId = folder.id
        try await waitUntil { outline.isEditing }
        let caret = try #require(outline.field?.currentEditor())
        caret.selectedRange = NSRange(location: 3, length: 0)

        try await outline.waitForUpdate {
            outline.model.favorites = [SQLFavorite(name: "Pulled", query: "SELECT 1")]
        }
        try await waitUntil { outline.isEditing }
        let typing = try #require(outline.field?.currentEditor() as? NSTextView)
        typing.insertText("X", replacementRange: typing.selectedRange())

        #expect(outline.field?.stringValue == "FolXder")
    }

    @Test("A reload before the first keystroke keeps the new name selected, so typing replaces it")
    func reloadKeepsTheNameSelected() async throws {
        let outline = OutlineWindow()
        defer { outline.close() }
        let folder = SQLFavoriteFolder(name: "New Folder")
        outline.model.renamingFolderId = folder.id
        outline.model.folders = [folder]
        try await waitUntil { outline.isEditing }

        try await outline.waitForUpdate {
            outline.model.favorites = [SQLFavorite(name: "Pulled", query: "SELECT 1")]
        }
        try await waitUntil { outline.isEditing }
        let typing = try #require(outline.field?.currentEditor() as? NSTextView)
        typing.insertText("Reports", replacementRange: typing.selectedRange())

        #expect(outline.field?.stringValue == "Reports")
    }

    @Test("Asking to rename another folder ends the rename running and starts the new one")
    func anotherFolderTakesOver() async throws {
        let outline = OutlineWindow()
        defer { outline.close() }
        let first = SQLFavoriteFolder(name: "First")
        let second = SQLFavoriteFolder(name: "Second")
        try await outline.waitForUpdate {
            outline.model.folders = [first, second]
        }
        outline.model.renamingFolderId = first.id
        try await waitUntil { outline.isEditing && outline.field?.stringValue == "First" }

        outline.model.renamingFolderId = second.id

        try await waitUntil { outline.isEditing && outline.field?.stringValue == "Second" }
        #expect(outline.model.cancels == [first.id])
        #expect(outline.model.renamingFolderId == second.id)
    }
}
