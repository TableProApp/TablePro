//
//  SaveQueryFoldersTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct SaveQueryFoldersTests {
    private let connection = UUID()
    private let other = UUID()

    private func folder(_ name: String, connection: UUID?) -> SQLFavoriteFolder {
        SQLFavoriteFolder(name: name, connectionId: connection)
    }

    @Test("A query for this connection may go in its folders and the global ones, never another connection's")
    func connectionScope() {
        let mine = folder("Mine", connection: connection)
        let global = folder("Shared", connection: nil)
        let theirs = folder("Theirs", connection: other)
        let selectable = SaveQueryFolders.selectable(
            from: [mine, global, theirs], scope: connection, original: nil, selected: nil
        )
        #expect(selectable.map(\.name) == ["Mine", "Shared"])
        #expect(SaveQueryFolders.hidesFolders([mine, global, theirs], scope: connection))
    }

    @Test("A global query may go only in a global folder")
    func globalScope() {
        let mine = folder("Mine", connection: connection)
        let global = folder("Shared", connection: nil)
        let selectable = SaveQueryFolders.selectable(from: [mine, global], scope: nil, original: nil, selected: nil)
        #expect(selectable.map(\.name) == ["Shared"])
        #expect(SaveQueryFolders.hidesFolders([mine, global], scope: nil))
        #expect(!SaveQueryFolders.hidesFolders([global], scope: nil))
    }

    @Test("The folder a query already sits in stays while it is still the selection, so Save never moves it")
    func originalFolderStaysWhileSelected() {
        let theirs = folder("Theirs", connection: other)
        let kept = SaveQueryFolders.selectable(from: [], scope: connection, original: theirs, selected: theirs.id)
        #expect(kept.map(\.name) == ["Theirs"])
        let dropped = SaveQueryFolders.selectable(from: [], scope: connection, original: theirs, selected: nil)
        #expect(dropped.isEmpty)
    }

    @Test("A keyword that clashes is a warning that still saves; a blank name never saves")
    func keywordAndNameValidation() {
        #expect(SQLFavoriteEditValidation.canSave(isNameBlank: false, keywordValidation: .warning("shadows a keyword")))
        #expect(!SQLFavoriteEditValidation.canSave(isNameBlank: false, keywordValidation: .error("taken")))
        #expect(!SQLFavoriteEditValidation.canSave(isNameBlank: true, keywordValidation: .valid))
    }
}
