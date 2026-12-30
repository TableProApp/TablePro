//
//  FavoritesOutlineDropTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProFFI
import Testing

@MainActor
struct FavoritesOutlineDropTests {
    private typealias Fixture = QueryMoveFixture

    @MainActor
    private final class Outline {
        let view = FavoritesNSOutlineView()
        let coordinator: FavoritesOutlineCoordinator<Text>
        private let record = Record()

        init(_ input: FavoritesOutlineInput) {
            let log = record
            coordinator = FavoritesOutlineCoordinator(owner: FavoritesOutlineView(
                input: input,
                selection: .constant(nil),
                rowSizePreference: .matchSystem,
                actions: FavoritesOutlineActions(
                    primaryAction: { _ in },
                    deleteSelection: { _ in },
                    commitRename: { _, _ in },
                    cancelRename: { _ in },
                    performMenuCommand: { _ in },
                    moveQueries: { request, _, _ in log.moves.append(request) }
                ),
                row: { Text($0.id) }
            ))
            let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("FavoritesColumn"))
            view.addTableColumn(column)
            view.outlineTableColumn = column
            view.dataSource = coordinator
            view.delegate = coordinator
            coordinator.attach(outlineView: view)
        }

        var sent: [QueryMoveRequest] { record.moves }

        func node(_ id: String) throws -> FavoritesOutlineNode {
            try #require(coordinator.node(forId: id))
        }

        // The rows as the list itself puts them on the pasteboard, dropped on `target`.
        func drop(_ ids: [String], on target: FavoritesOutlineNode?, index: Int = NSOutlineViewDropOnItemIndex) throws -> Bool {
            let writers = try ids.map { try #require(coordinator.outlineView(view, pasteboardWriterForItem: try node($0))) }
            let drag = Drag(source: view, writers: writers)
            defer { drag.draggingPasteboard.releaseGlobally() }
            guard coordinator.outlineView(view, validateDrop: drag, proposedItem: target, proposedChildIndex: index) == .move else {
                return false
            }
            return coordinator.outlineView(view, acceptDrop: drag, item: target, childIndex: index)
        }
    }

    @MainActor
    private final class Record {
        var moves: [QueryMoveRequest] = []
    }

    @MainActor
    private final class Drag: NSObject, NSDraggingInfo {
        let draggingPasteboard = NSPasteboard(name: NSPasteboard.Name("FavoritesOutlineDropTests-\(UUID().uuidString)"))
        let draggingSource: Any?
        var draggingFormation = NSDraggingFormation.default
        var animatesToDestination = false
        var numberOfValidItemsForDrop = 1

        init(source: Any, writers: [any NSPasteboardWriting]) {
            draggingSource = source
            super.init()
            draggingPasteboard.clearContents()
            draggingPasteboard.writeObjects(writers)
        }

        var draggingDestinationWindow: NSWindow? { nil }
        var draggingSourceOperationMask: NSDragOperation { [.copy, .move] }
        var draggingLocation: NSPoint { .zero }
        var draggedImageLocation: NSPoint { .zero }
        nonisolated var draggedImage: NSImage? { nil }
        var draggingSequenceNumber: Int { 1 }
        var springLoadingHighlight: NSSpringLoadingHighlight { .none }

        func slideDraggedImage(to screenPoint: NSPoint) {}
        func resetSpringLoading() {}
        override nonisolated func namesOfPromisedFilesDropped(atDestination dropDestination: URL) -> [String]? { nil }
        func enumerateDraggingItems(
            options enumOpts: NSDraggingItemEnumerationOptions,
            for view: NSView?,
            classes classArray: [AnyClass],
            searchOptions: [NSPasteboard.ReadingOptionKey: Any],
            using block: @escaping (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void
        ) {}
    }

    private static let own = SQLFavorite(name: "Mine", query: "select 1")
    private static let ownFolder = SQLFavoriteFolder(name: "Drafts", connectionId: UUID())

    private static func outline(teams: [TeamLibraryTeam] = Fixture.teams) -> Outline {
        let inFolder = Fixture.query("q1", folder: "f1")
        return Outline(FavoritesOutlineInput(
            connectionId: UUID(),
            activeDatabase: nil,
            databaseGroups: [],
            databaseEntityName: "",
            databaseEntityNamePlural: "",
            isNarrowingDatabases: false,
            tables: [],
            queryNodes: [.folder(ownFolder, children: []), .favorite(own)],
            teamSections: [
                TeamLibrarySection(
                    teamID: Fixture.acme,
                    title: "Acme",
                    nodes: [Fixture.folder("f1", children: [inFolder]), Fixture.query("q2")]
                ),
                TeamLibrarySection(teamID: Fixture.beta, title: "Beta", nodes: [])
            ],
            renamingFolderId: nil,
            allFolders: [ownFolder],
            teamLibraryTeams: teams,
            hasTeamLibraryConflicts: false,
            moveRules: QueryMoveRules(teams: teams)
        ))
    }

    private static func row(_ id: String) -> String { FavoritesOutlineNode.teamQueryId("\(Fixture.acme)/\(id)") }
    private static let folderRow = FavoritesOutlineNode.teamFolderId("\(Fixture.acme)/f1")
    private static let ownRow = FavoriteNode.favorite(own).id

    @Test("A drop on a team's title goes to its top level, on a folder into it, on a query beside that query")
    func ontoATeam() throws {
        let outline = Self.outline()

        #expect(try outline.drop([Self.ownRow], on: outline.node(FavoritesOutlineNode.teamHeaderId(Fixture.beta))))
        #expect(try outline.drop([Self.ownRow], on: outline.node(Self.folderRow)))
        #expect(try outline.drop([Self.ownRow], on: outline.node(Self.row("q2"))))

        #expect(outline.sent.map(\.to) == [.team(Fixture.beta), .team(Fixture.acme), .team(Fixture.acme)])
        #expect(outline.sent.map(\.toFolder) == [nil, "f1", nil])
    }

    @Test("A drop between two rows belongs to the section of the row above it")
    func betweenRows() throws {
        let outline = Self.outline()
        // My Queries, Drafts, Mine, Acme, f1, q2, Beta.
        #expect(try outline.drop([Self.ownRow], on: nil, index: 6))
        #expect(outline.sent.map(\.to) == [.team(Fixture.acme)])
    }

    @Test("A folder of one connection sends another connection's query to the top level of My Queries")
    func ontoAConnectionsFolder() throws {
        let outline = Self.outline()
        let folder = FavoriteNode.folder(Self.ownFolder, children: []).id

        #expect(try outline.drop([Self.row("q2")], on: outline.node(folder)))
        #expect(outline.sent.map(\.to) == [.myQueries])
        #expect(outline.sent.map(\.toFolder) == [nil])
    }

    @Test("A drop in its own section, into a team that takes none, or of rows from two places does nothing")
    func refusedDrops() throws {
        let outline = Self.outline()
        #expect(try !outline.drop([Self.row("q2")], on: outline.node(Self.folderRow)))
        #expect(try !outline.drop([Self.ownRow, Self.row("q2")], on: outline.node(FavoritesOutlineNode.teamHeaderId(Fixture.beta))))

        let closed = Self.outline(teams: [])
        #expect(try !closed.drop([Self.ownRow], on: closed.node(FavoritesOutlineNode.teamHeaderId(Fixture.acme))))
        #expect(outline.sent.isEmpty && closed.sent.isEmpty)
    }
}
