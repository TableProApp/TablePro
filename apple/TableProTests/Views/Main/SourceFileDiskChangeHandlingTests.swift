//
//  SourceFileDiskChangeHandlingTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import TableProUIModels
@testable import TableProUtilities
import Testing

@MainActor
struct SourceFileDiskChangeHandlingTests {
    private struct Harness {
        let coordinator: MainContentCoordinator
        let actions: MainContentCommandActions
    }

    private func makeHarness() -> Harness {
        let connection = TestFixtures.makeConnection(database: "db_a")
        let coordinator = SessionStateFactory.create(connection: connection, payload: nil).coordinator

        var selectedTables: Set<DatabaseTreeTableRef> = []
        var pendingTruncates: Set<DatabaseTreeTableRef> = []
        var pendingDeletes: Set<DatabaseTreeTableRef> = []
        var tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions] = [:]

        let actions = MainContentCommandActions(
            coordinator: coordinator,
            connection: connection,
            selectedTables: Binding(get: { selectedTables }, set: { selectedTables = $0 }),
            pendingTruncates: Binding(get: { pendingTruncates }, set: { pendingTruncates = $0 }),
            pendingDeletes: Binding(get: { pendingDeletes }, set: { pendingDeletes = $0 }),
            tableOperationOptions: Binding(
                get: { tableOperationOptions },
                set: { tableOperationOptions = $0 }
            ),
            trailingPaneState: TrailingPaneState()
        )
        actions.chooseSaveURL = { _ in
            Issue.record("Save As was not expected")
            return nil
        }
        return Harness(coordinator: coordinator, actions: actions)
    }

    private func makeFolder() throws -> URL {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("source-file-disk-change-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }

    private func openFileTab(
        at url: URL,
        bytes: Data = Data("SELECT 1".utf8),
        editedTo query: String,
        in coordinator: MainContentCoordinator
    ) throws -> UUID {
        try bytes.write(to: url)
        let loaded = try #require(FileTextLoader.load(url))
        coordinator.tabManager.addTab(
            initialQuery: loaded.content,
            sourceFileURL: url,
            sourceFileStamp: loaded.stamp
        )
        let id = try #require(coordinator.tabManager.selectedTabId)
        coordinator.tabManager.mutate(tabId: id) { $0.content.query = query }
        return id
    }

    private func overwriteInPlace(_ url: URL, with contents: String) throws {
        let handle = try FileHandle(forWritingTo: url)
        try handle.truncate(atOffset: 0)
        try handle.write(contentsOf: Data(contents.utf8))
        try handle.close()
    }

    private func refreshDiskChanges(of coordinator: MainContentCoordinator) async {
        coordinator.refreshSourceFileDiskChanges()
        await coordinator.sourceFileDiskChangeMonitor.waitUntilIdle()
    }

    private func tab(_ id: UUID, in coordinator: MainContentCoordinator) -> QueryTab? {
        coordinator.tabManager.tabs.first { $0.id == id }
    }

    private func isModified(_ change: SourceFileDiskChange?) -> Bool {
        guard case .modified(_)? = change else { return false }
        return true
    }

    // MARK: - Detection

    @Test("A tab whose file was deleted is told the file is missing")
    func refreshMarksADeletedFileMissing() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 1", in: harness.coordinator)

        try FileManager.default.removeItem(at: url)
        await refreshDiskChanges(of: harness.coordinator)

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)
    }

    // Changed on purpose (NA-46): a tab with nothing to lose takes the file's new text without asking.
    @Test("A clean tab whose file changed on disk reloads it with no notice")
    func cleanTabReloadsSilently() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 1", in: harness.coordinator)

        try overwriteInPlace(url, with: "SELECT 22")
        await refreshDiskChanges(of: harness.coordinator)

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == nil)
        #expect(tab(id, in: harness.coordinator)?.content.query == "SELECT 22")
        #expect(tab(id, in: harness.coordinator)?.content.isFileDirty == false)
    }

    @Test("A changed-on-disk notice becomes the missing notice when the file is then deleted")
    func refreshTurnsAModifiedNoticeIntoMissing() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 9", in: harness.coordinator)

        try overwriteInPlace(url, with: "SELECT 22")
        await refreshDiskChanges(of: harness.coordinator)
        #expect(isModified(tab(id, in: harness.coordinator)?.content.diskChange))

        try FileManager.default.removeItem(at: url)
        await refreshDiskChanges(of: harness.coordinator)

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)
    }

    // Changed on purpose (NA-46): a file renamed or moved on its volume is followed, as a document follows its file.
    @Test("A file moved on its volume keeps its tab, which takes the new path and name")
    func movedFileIsFollowed() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let renamed = folder.appendingPathComponent("monthly.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 1", in: harness.coordinator)
        let namedAfterFile = tab(id, in: harness.coordinator)?.title == QueryTab.fileDisplayTitle(for: url)

        try FileManager.default.moveItem(at: url, to: renamed)
        await refreshDiskChanges(of: harness.coordinator)

        let followed = try #require(tab(id, in: harness.coordinator))
        #expect(followed.content.diskChange == nil)
        #expect(followed.content.sourceFileURL?.standardizedFileURL.path == renamed.standardizedFileURL.path)
        #expect(followed.title == (namedAfterFile ? QueryTab.fileDisplayTitle(for: renamed) : followed.title))
    }

    @Test("A renamed folder takes its file, and the tab follows")
    func renamedFolderIsFollowed() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let queries = folder.appendingPathComponent("queries", isDirectory: true)
        try FileManager.default.createDirectory(at: queries, withIntermediateDirectories: true)
        let id = try openFileTab(at: queries.appendingPathComponent("report.sql"), editedTo: "SELECT 1", in: harness.coordinator)

        let archive = folder.appendingPathComponent("archive", isDirectory: true)
        try FileManager.default.moveItem(at: queries, to: archive)
        await refreshDiskChanges(of: harness.coordinator)

        let followed = try #require(tab(id, in: harness.coordinator))
        #expect(followed.content.diskChange == nil)
        #expect(followed.content.sourceFileURL?.standardizedFileURL.path == archive.appendingPathComponent("report.sql").standardizedFileURL.path)
    }

    // The stamp is read through a symlink, so it names the file the link points at, which never moved.
    @Test("A deleted symlink reads as deleted, not as the file it pointed at")
    func deletedSymlinkIsNotFollowed() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let original = folder.appendingPathComponent("original.sql")
        try Data("SELECT 1".utf8).write(to: original)
        let link = folder.appendingPathComponent("report.sql")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: original)
        let loaded = try #require(FileTextLoader.load(link))
        harness.coordinator.tabManager.addTab(initialQuery: loaded.content, sourceFileURL: link, sourceFileStamp: loaded.stamp)
        let id = try #require(harness.coordinator.tabManager.selectedTabId)

        try FileManager.default.removeItem(at: link)
        await refreshDiskChanges(of: harness.coordinator)

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)
        #expect(tab(id, in: harness.coordinator)?.content.sourceFileURL == link)
    }

    @Test("A file moved to a Trash reads as deleted, and putting it back clears the notice")
    func refreshClearsTheMarkWhenTheFileReturns() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let trash = folder.appendingPathComponent(".Trash", isDirectory: true)
        try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
        let parked = trash.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 1", in: harness.coordinator)

        try FileManager.default.moveItem(at: url, to: parked)
        await refreshDiskChanges(of: harness.coordinator)
        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)

        try FileManager.default.moveItem(at: parked, to: url)
        await refreshDiskChanges(of: harness.coordinator)

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == nil)
    }

    @Test("The window becoming key checks every file tab against the disk")
    func windowBecomingKeyChecksTheDisk() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 1", in: harness.coordinator)

        try FileManager.default.removeItem(at: url)
        harness.coordinator.handleWindowDidBecomeKey()
        await harness.coordinator.sourceFileDiskChangeMonitor.waitUntilIdle()

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)
    }

    @Test("A dismissed notice stays closed until the file changes again")
    func dismissedNoticeStaysClosedUntilTheNextChange() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 9", in: harness.coordinator)

        try overwriteInPlace(url, with: "SELECT 22")
        await refreshDiskChanges(of: harness.coordinator)
        harness.coordinator.tabManager.mutate(tabId: id) { FileTabBaseline.dismissDiskChange(in: &$0.content) }
        await refreshDiskChanges(of: harness.coordinator)
        #expect(tab(id, in: harness.coordinator)?.content.diskChange == nil)

        try overwriteInPlace(url, with: "SELECT 333")
        await refreshDiskChanges(of: harness.coordinator)

        #expect(isModified(tab(id, in: harness.coordinator)?.content.diskChange))
    }

    @Test("A dismissed missing notice comes back when the file goes missing again")
    func dismissedMissingNoticeReturnsOnTheNextDeletion() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        // Into a Trash, which reads as deleted: a move anywhere else is followed.
        let trash = folder.appendingPathComponent(".Trash", isDirectory: true)
        try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
        let parked = trash.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 1", in: harness.coordinator)

        try FileManager.default.moveItem(at: url, to: parked)
        await refreshDiskChanges(of: harness.coordinator)
        harness.coordinator.tabManager.mutate(tabId: id) { FileTabBaseline.dismissDiskChange(in: &$0.content) }
        await refreshDiskChanges(of: harness.coordinator)
        #expect(tab(id, in: harness.coordinator)?.content.diskChange == nil)

        try FileManager.default.moveItem(at: parked, to: url)
        await refreshDiskChanges(of: harness.coordinator)
        #expect(tab(id, in: harness.coordinator)?.content.dismissedDiskChange == nil)

        try FileManager.default.moveItem(at: url, to: parked)
        await refreshDiskChanges(of: harness.coordinator)

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)
    }

    @Test("A check whose tab was saved while the disk was read leaves the tab alone")
    func checkOutrunByASaveIsDiscarded() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 1", in: harness.coordinator)
        let tabManager = harness.coordinator.tabManager
        let monitor = SourceFileDiskChangeMonitor(tabManager: tabManager) { urls in
            await MainActor.run {
                try? "SELECT 2".write(to: url, atomically: true, encoding: .utf8)
                tabManager.mutate(tabId: id) {
                    FileTabBaseline.recordWrite(of: "SELECT 2", to: url, as: .utf8, in: &$0.content)
                }
            }
            return urls.map { _ in nil }
        }

        monitor.refresh()
        await monitor.waitUntilIdle()

        #expect(tab(id, in: harness.coordinator)?.content.diskChange == nil)
    }

    // MARK: - Save gate

    @Test("Batch save refuses a file an older copy was restored over")
    func batchSaveRefusesAnOlderRestore() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        try "SELECT 1".write(to: url, atomically: true, encoding: .utf8)
        var restoredTab = QueryTab(title: "report", query: "SELECT 1")
        restoredTab.content.sourceFileURL = url
        FileTabBaseline.hydrate(&restoredTab)
        restoredTab.content.query = "SELECT 2"
        harness.coordinator.tabManager.adoptTab(restoredTab)

        try overwriteInPlace(url, with: "SELECT 0")
        try FileManager.default.setAttributes(
            [.modificationDate: Date(timeIntervalSinceNow: -3_600)],
            ofItemAtPath: url.path
        )
        let saved = await harness.actions.saveFiles([(tab: restoredTab, url: url)]).contains(restoredTab.id)

        #expect(!saved)
        #expect(try String(contentsOf: url, encoding: .utf8) == "SELECT 0")
        #expect(isModified(tab(restoredTab.id, in: harness.coordinator)?.content.diskChange))
    }

    @Test("Save on close stands down while the changed-on-disk conflict is open")
    func saveOnCloseStandsDownForAConflict() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 2", in: harness.coordinator)

        try overwriteInPlace(url, with: "SELECT 0")
        try FileManager.default.setAttributes(
            [.modificationDate: Date(timeIntervalSinceNow: -3_600)],
            ofItemAtPath: url.path
        )
        let mayClose = await harness.actions.saveSelectedTabWork()

        #expect(!mayClose)
        #expect(harness.coordinator.fileConflictRequest?.tabId == id)
        #expect(try String(contentsOf: url, encoding: .utf8) == "SELECT 0")
    }

    @Test("Saving a tab whose file was deleted does not recreate the file")
    func saveDoesNotRecreateADeletedFile() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 2", in: harness.coordinator)
        let dirty = try #require(tab(id, in: harness.coordinator))

        try FileManager.default.removeItem(at: url)
        let saved = await harness.actions.saveFiles([(tab: dirty, url: url)]).contains(dirty.id)

        #expect(!saved)
        #expect(!FileManager.default.fileExists(atPath: url.path))
        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)
    }

    @Test("Saving a tab whose file is still in place writes it")
    func saveWritesAFileStillInPlace() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 2", in: harness.coordinator)
        let dirty = try #require(tab(id, in: harness.coordinator))

        let saved = await harness.actions.saveFiles([(tab: dirty, url: url)]).contains(dirty.id)

        #expect(saved)
        #expect(try String(contentsOf: url, encoding: .utf8) == "SELECT 2")
        #expect(tab(id, in: harness.coordinator)?.content.diskChange == nil)
    }

    @Test("Save on close for a deleted file lets the close go on once Save As writes a new file")
    func saveOnCloseProceedsAfterSaveAs() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let replacement = folder.appendingPathComponent("report copy.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 2", in: harness.coordinator)
        harness.actions.chooseSaveURL = { _ in replacement }

        try FileManager.default.removeItem(at: url)
        let mayClose = await harness.actions.saveSelectedTabWork()

        #expect(mayClose)
        #expect(!FileManager.default.fileExists(atPath: url.path))
        #expect(try String(contentsOf: replacement, encoding: .utf8) == "SELECT 2")
        #expect(tab(id, in: harness.coordinator)?.content.sourceFileURL == replacement)
        #expect(tab(id, in: harness.coordinator)?.content.isFileDirty == false)
    }

    @Test("Save on close for a deleted file stands down when Save As is cancelled")
    func saveOnCloseStandsDownWhenSaveAsIsCancelled() async throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("report.sql")
        let id = try openFileTab(at: url, editedTo: "SELECT 2", in: harness.coordinator)
        harness.actions.chooseSaveURL = { _ in nil }

        try FileManager.default.removeItem(at: url)
        let mayClose = await harness.actions.saveSelectedTabWork()

        #expect(!mayClose)
        #expect(!FileManager.default.fileExists(atPath: url.path))
        #expect(tab(id, in: harness.coordinator)?.content.diskChange == .missing)
    }

    // MARK: - Trash

    @Test("A file the Trash refuses is reported and left where it was")
    func trashFailureIsReported() throws {
        let harness = makeHarness()
        defer { harness.coordinator.teardown() }
        var reportedTitles: [String] = []
        harness.coordinator.presentError = { presentation, _ in reportedTitles.append(presentation.title) }

        let folder = try makeFolder()
        let url = folder.appendingPathComponent("report.sql")
        try "SELECT 1".write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: folder.path)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: folder.path)
            try? FileManager.default.removeItem(at: folder)
        }
        let favorite = LinkedSQLFavorite(
            folderId: UUID(),
            fileURL: url,
            relativePath: "report.sql",
            name: "report",
            mtime: Date(),
            fileSize: 8
        )

        let trashed = harness.coordinator.trashLinkedFavorite(favorite)

        #expect(!trashed)
        #expect(reportedTitles == [String(localized: "Couldn't Move the File to the Trash")])
        #expect(FileManager.default.fileExists(atPath: url.path))
    }
}
