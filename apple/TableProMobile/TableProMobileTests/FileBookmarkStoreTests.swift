import Foundation
@testable import TableProMobile
import Testing

@Suite("FileBookmarkStore")
struct FileBookmarkStoreTests {
    private func makeStore() -> (FileBookmarkStore, String) {
        let suiteName = "test.fileBookmark.\(UUID().uuidString)"
        return (FileBookmarkStore(suiteName: suiteName), suiteName)
    }

    @Test("saves and resolves a bookmark for a connection id")
    func saveAndRead() {
        let (store, suiteName) = makeStore()
        defer { UserDefaults().removePersistentDomain(forName: suiteName) }

        let id = UUID()
        let bookmark = Data("bookmark-bytes".utf8)
        store.save(bookmark, for: id)

        #expect(store.bookmark(for: id) == bookmark)
    }

    @Test("returns nil for an unknown connection id")
    func missingReturnsNil() {
        let (store, suiteName) = makeStore()
        defer { UserDefaults().removePersistentDomain(forName: suiteName) }

        #expect(store.bookmark(for: UUID()) == nil)
    }

    @Test("delete removes a stored bookmark")
    func deleteRemoves() {
        let (store, suiteName) = makeStore()
        defer { UserDefaults().removePersistentDomain(forName: suiteName) }

        let id = UUID()
        store.save(Data("x".utf8), for: id)
        store.delete(for: id)

        #expect(store.bookmark(for: id) == nil)
    }

    @Test("A bookmark is for the path its file was chosen as, and a copy for the same one")
    func chosenPathNamesTheFile() {
        let (store, suiteName) = makeStore()
        defer { UserDefaults().removePersistentDomain(forName: suiteName) }

        let id = UUID()
        let copy = UUID()
        store.save(Data("x".utf8), for: id, chosenAs: "/data/a.duckdb")
        store.copy(from: id, to: copy)

        for saved in [id, copy] {
            #expect(!store.isForAnotherFile(than: "/data/a.duckdb", for: saved))
            #expect(store.isForAnotherFile(than: "/data/b.duckdb", for: saved))
        }
        store.delete(for: id)
        #expect(!store.isForAnotherFile(than: "/data/b.duckdb", for: id))
    }

    @Test("A bookmark saved without a path is for the path its file had when it was made")
    func recordedPathNamesTheFile() throws {
        let (store, suiteName) = makeStore()
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("bookmark-\(UUID().uuidString).duckdb")
        try Data().write(to: file)
        defer {
            UserDefaults().removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: file)
        }

        let id = UUID()
        store.save(try file.bookmarkData(), for: id)

        #expect(!store.isForAnotherFile(than: file.path, for: id))
        #expect(store.isForAnotherFile(than: "/data/b.duckdb", for: id))
    }

    @Test("A choice is for the path it was chosen as, though its bookmark has followed the file to another")
    func chosenPathOutweighsTheRecordedOne() throws {
        let (store, suiteName) = makeStore()
        let renamed = FileManager.default.temporaryDirectory.appendingPathComponent("bookmark-\(UUID().uuidString).duckdb")
        try Data().write(to: renamed)
        defer {
            UserDefaults().removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: renamed)
        }

        let id = UUID()
        store.save(try renamed.bookmarkData(), for: id, chosenAs: "/data/a.duckdb")

        #expect(store.isForAnotherFile(than: renamed.path, for: id))
        #expect(!store.isForAnotherFile(than: "/data/a.duckdb", for: id))
    }

    @Test("A path saved with one bookmark is never read with another, as the previous stable writes the bookmark alone")
    func pathIsReadWithItsBookmark() throws {
        let (store, suiteName) = makeStore()
        let other = FileManager.default.temporaryDirectory.appendingPathComponent("bookmark-\(UUID().uuidString).duckdb")
        try Data().write(to: other)
        defer {
            UserDefaults().removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: other)
        }

        let id = UUID()
        store.save(Data("x".utf8), for: id, chosenAs: "/data/a.duckdb")
        let written = try other.bookmarkData()
        let previousStable = try #require(UserDefaults(suiteName: suiteName))
        previousStable.set(written, forKey: "com.TablePro.fileBookmark.\(id.uuidString)")

        #expect(store.choice(for: id) == FileBookmarkStore.Choice(bookmark: written, chosenPath: nil))
        #expect(store.isForAnotherFile(than: "/data/a.duckdb", for: id))
        #expect(!store.isForAnotherFile(than: other.path, for: id))
    }

    @Test("A stale bookmark is replaced only while the choice it was read with is still the one saved")
    func refreshNeedsTheSameChoice() throws {
        let (store, suiteName) = makeStore()
        defer { UserDefaults().removePersistentDomain(forName: suiteName) }

        let id = UUID()
        store.save(Data("a".utf8), for: id, chosenAs: "/data/a.duckdb")
        let opened = try #require(store.choice(for: id))
        store.save(Data("b".utf8), for: id, chosenAs: "/data/b.duckdb")
        let chosenSince = try #require(store.choice(for: id))

        #expect(!store.refresh(opened, with: Data("a2".utf8), chosenAs: "/data/a.duckdb", for: id))
        #expect(store.choice(for: id) == chosenSince)
        #expect(store.refresh(chosenSince, with: Data("b2".utf8), chosenAs: "/data/b.duckdb", for: id))
        #expect(store.choice(for: id) == FileBookmarkStore.Choice(bookmark: Data("b2".utf8), chosenPath: "/data/b.duckdb"))
    }

    @Test("A choice read with the path spelled with other characters is not the one saved")
    func refreshComparesThePathsBytes() {
        let (store, suiteName) = makeStore()
        defer { UserDefaults().removePersistentDomain(forName: suiteName) }

        let id = UUID()
        let decomposed = "/data/cafe\u{301}.duckdb"
        let composed = "/data/caf\u{E9}.duckdb"
        store.save(Data("a".utf8), for: id, chosenAs: decomposed)
        let respelled = FileBookmarkStore.Choice(bookmark: Data("a".utf8), chosenPath: composed)

        #expect(!store.refresh(respelled, with: Data("a2".utf8), chosenAs: composed, for: id))
        #expect(store.choice(for: id)?.chosenPath.map { Array($0.utf8) } == Array(decomposed.utf8))
    }

    @Test("A file chosen in one store is never replaced by a refresh another store checked before it")
    func refreshIsAtomicAcrossStores() throws {
        let suiteName = "test.fileBookmark.\(UUID().uuidString)"
        defer { UserDefaults().removePersistentDomain(forName: suiteName) }
        let opening = FileBookmarkStore(suiteName: suiteName)
        let choosing = FileBookmarkStore(suiteName: suiteName)
        let chosen = FileBookmarkStore.Choice(bookmark: Data("b".utf8), chosenPath: "/data/b.duckdb")

        // Either order leaves the file chosen: a refresh before the save is replaced, one after it finds another choice.
        for _ in 0..<300 {
            let id = UUID()
            opening.save(Data("a".utf8), for: id, chosenAs: "/data/a.duckdb")
            let opened = try #require(opening.choice(for: id))
            DispatchQueue.concurrentPerform(iterations: 2) { index in
                if index == 0 {
                    opening.refresh(opened, with: Data("a2".utf8), chosenAs: "/data/a.duckdb", for: id)
                } else {
                    choosing.save(chosen.bookmark, for: id, chosenAs: chosen.chosenPath)
                }
            }
            #expect(opening.choice(for: id) == chosen)
        }
    }
}
