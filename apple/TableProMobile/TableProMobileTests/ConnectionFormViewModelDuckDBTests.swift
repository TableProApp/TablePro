import Foundation
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
@Suite("ConnectionFormViewModel DuckDB")
struct ConnectionFormViewModelDuckDBTests {
    @Test("DuckDB is a file-based type")
    func isFileBased() {
        let vm = ConnectionFormViewModel()
        vm.type = .duckdb
        #expect(vm.isFileBased)
    }

    @Test("in-memory mode sets the database to the in-memory sentinel and allows saving")
    func inMemoryEnablesSave() {
        let vm = ConnectionFormViewModel()
        vm.type = .duckdb
        vm.duckDBInMemory = true

        #expect(vm.database == LocalDatabaseLocation.inMemoryPath)
        #expect(vm.canSave)
        #expect(vm.selectedFileURL == nil)
    }

    @Test("disabling in-memory clears the sentinel path")
    func disablingInMemoryClearsPath() {
        let vm = ConnectionFormViewModel()
        vm.type = .duckdb
        vm.duckDBInMemory = true
        vm.duckDBInMemory = false

        #expect(vm.database.isEmpty)
        #expect(!vm.canSave)
    }

    @Test("create new database uses the .duckdb extension")
    func createNewUsesDuckDBExtension() throws {
        let fixture = try AppStateFixture()
        let vm = fixture.makeFormViewModel()
        vm.type = .duckdb
        vm.newDatabaseName = "analytics"
        vm.createNewDatabase()

        #expect(vm.database == fixture.documentsFile("analytics.duckdb").path)
        #expect(vm.canSave)
    }

    @Test("A DuckDB file picked inside Documents is used in place, with no bookmark")
    func documentsPickNeedsNoBookmark() throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        try Data().write(to: file)
        let vm = fixture.makeFormViewModel()
        vm.type = .duckdb

        vm.handleDuckDBFilePicker(.success([file]))

        #expect(vm.database == file.path)
        #expect(vm.pendingFile == .documentsFile)
    }

    @Test("An in-memory DuckDB connection opens the form in in-memory mode")
    func inMemoryConnectionHydrates() {
        let stored = DatabaseConnection(type: .duckdb, database: LocalDatabaseLocation.inMemoryPath)
        let vm = ConnectionFormViewModel(editing: stored)

        #expect(vm.duckDBInMemory)
        #expect(vm.selectedFileURL == nil)
        #expect(vm.database == LocalDatabaseLocation.inMemoryPath)
    }

    @Test("switching type away from DuckDB resets in-memory state")
    func switchingTypeResets() {
        let vm = ConnectionFormViewModel()
        vm.type = .duckdb
        vm.duckDBInMemory = true
        vm.type = .mysql

        #expect(!vm.duckDBInMemory)
        #expect(vm.database.isEmpty)
    }

    // MARK: - File access

    private let grant = FileBoundGrant.duckDBFileAccess

    private func stored(_ file: URL, allowing allowed: String?) -> DatabaseConnection {
        DatabaseConnection(
            name: "Cube", type: .duckdb, port: 0, database: file.path,
            additionalFields: allowed.map { grant.setting(true, for: $0, in: [:]) } ?? [:]
        )
    }

    @Test("The form opens with file access as it reads for the file it names")
    func formShowsTheEffectiveAccess() throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        var bare = stored(file, allowing: nil)
        bare.additionalFields[grant.fieldId] = "true"

        #expect(fixture.makeFormViewModel(editing: stored(file, allowing: file.path)).duckDBAllowsFileAccess)
        #expect(!fixture.makeFormViewModel(editing: stored(file, allowing: "/data/other.duckdb")).duckDBAllowsFileAccess)
        #expect(!fixture.makeFormViewModel(editing: bare).duckDBAllowsFileAccess)
    }

    @Test("Access is for the file on screen: both fields are written, and off takes the file out")
    func accessIsWrittenWithItsFile() throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        let vm = fixture.makeFormViewModel(editing: stored(file, allowing: nil))
        vm.duckDBAllowsFileAccess = true
        let on = vm.applyingEdits(to: stored(file, allowing: nil)).additionalFields

        let allowed = stored(file, allowing: file.path)
        let editing = fixture.makeFormViewModel(editing: allowed)
        editing.duckDBAllowsFileAccess = false
        let off = editing.applyingEdits(to: allowed).additionalFields

        #expect(on == [grant.fieldId: "true", grant.pathFieldId: file.path])
        #expect(off == [grant.fieldId: "false"])
    }

    @Test("Choosing, creating or clearing a file, and in-memory mode, turn access off")
    func anotherFileTurnsAccessOff() throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        let other = fixture.documentsFile("other.duckdb")
        try Data().write(to: other)
        let changes: [(String, (ConnectionFormViewModel) -> Void)] = [
            ("pick", { $0.handleDuckDBFilePicker(.success([other])) }),
            ("create", { $0.newDatabaseName = "new"; $0.createNewDatabase() }),
            ("clear", { $0.clearSelectedFile() }),
            ("in memory", { $0.duckDBInMemory = true }),
        ]
        for (name, change) in changes {
            let allowed = stored(file, allowing: file.path)
            let vm = fixture.makeFormViewModel(editing: allowed)
            change(vm)
            let fields = vm.applyingEdits(to: allowed).additionalFields
            #expect(!vm.duckDBAllowsFileAccess, "\(name)")
            #expect(fields == [grant.fieldId: "false"], "\(name)")
        }
    }

    @Test("Flipped here while another device moved the connection and gave the new file access, that choice stays")
    func movedElsewhereMeanwhile() throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        var moved = stored(file, allowing: "/data/other.duckdb")
        moved.database = "/data/other.duckdb"

        let turningOn = fixture.makeFormViewModel(editing: stored(file, allowing: nil))
        turningOn.duckDBAllowsFileAccess = true
        let turningOff = fixture.makeFormViewModel(editing: stored(file, allowing: file.path))
        turningOff.duckDBAllowsFileAccess = false

        for vm in [turningOn, turningOff] {
            let saved = vm.applyingEdits(to: moved)
            #expect(saved.database == "/data/other.duckdb")
            #expect(saved.additionalFields == grant.setting(true, for: "/data/other.duckdb", in: [:]))
        }
    }

    @Test("Another file chosen here is saved with the switch the form shows, though the stored access is for that file")
    func chosenFileTakesTheFormsSwitch() throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        let other = fixture.documentsFile("other.duckdb")
        try Data().write(to: other)
        var synced = stored(file, allowing: other.path)
        synced.database = file.path
        let vm = fixture.makeFormViewModel(editing: synced)

        vm.handleDuckDBFilePicker(.success([other]))
        vm.duckDBAllowsFileAccess = true
        vm.duckDBAllowsFileAccess = false
        let saved = vm.applyingEdits(to: synced)

        #expect(saved.database == other.path)
        #expect(saved.additionalFields == [grant.fieldId: "false"])
    }

    @Test("A file spelled with other characters is saved as chosen, without the first one's access")
    func otherSpellingIsAnotherFile() throws {
        let fixture = try AppStateFixture()
        let documents = fixture.documentsFile("cube.duckdb").deletingLastPathComponent().path
        let composed = documents + "/caf\u{E9}.duckdb"
        let decomposed = documents + "/cafe\u{301}.duckdb"
        let allowed = DatabaseConnection(
            name: "Cube", type: .duckdb, port: 0, database: composed,
            additionalFields: grant.setting(true, for: composed, in: [:])
        )
        let vm = fixture.makeFormViewModel(editing: allowed)
        #expect(vm.duckDBAllowsFileAccess)

        vm.database = decomposed
        let saved = vm.applyingEdits(to: allowed)

        #expect(Array(saved.database.utf8) == Array(decomposed.utf8))
        #expect(saved.additionalFields == [grant.fieldId: "false"])
    }

    @Test("Access can be given only once there is a file")
    func accessNeedsAFile() throws {
        let fixture = try AppStateFixture()
        let vm = fixture.makeFormViewModel()
        vm.type = .duckdb
        let before = vm.canAllowDuckDBFileAccess
        vm.newDatabaseName = "cube"
        vm.createNewDatabase()

        #expect(!before)
        #expect(vm.canAllowDuckDBFileAccess)
    }

    @Test("A file chosen for a connection is the one its bookmark is for, until another device names another")
    func savedBookmarkIsForTheChosenFile() async throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        let state = fixture.makeState(syncEnabled: false)
        let vm = fixture.makeFormViewModel()
        vm.type = .duckdb
        vm.handleDuckDBFilePicker(.success([picked]))

        let id = try #require(await vm.save(appState: state, secureStore: MockSecureStore()))

        #expect(!fixture.bookmarkStore.isForAnotherFile(than: picked.path, for: id))
        #expect(fixture.bookmarkStore.isForAnotherFile(than: "/data/other.duckdb", for: id))
    }

    @Test("A rename in one window keeps the file another window chose since, and that file's bookmark")
    func renameKeepsAFileChosenElsewhere() async throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        let state = fixture.makeState(syncEnabled: false)
        let inMemory = DatabaseConnection(
            name: "Scratch", type: .duckdb, port: 0, database: LocalDatabaseLocation.inMemoryPath
        )
        #expect(state.addConnection(inMemory))
        let renaming = fixture.makeFormViewModel(editing: inMemory)
        let choosing = fixture.makeFormViewModel(editing: inMemory)

        choosing.duckDBInMemory = false
        choosing.handleDuckDBFilePicker(.success([picked]))
        _ = try #require(await choosing.save(appState: state, secureStore: MockSecureStore()))
        renaming.name = "Renamed"
        _ = try #require(await renaming.save(appState: state, secureStore: MockSecureStore()))

        let saved = try #require(state.connections.first { $0.id == inMemory.id })
        #expect(saved.name == "Renamed")
        #expect(saved.database == picked.path)
        #expect(fixture.bookmarkStore.choice(for: inMemory.id) != nil)
        #expect(!fixture.bookmarkStore.isForAnotherFile(than: picked.path, for: inMemory.id))
    }

    @Test("A bookmark for a file the record no longer names reads as off, and choosing the file again starts off")
    func bookmarkForAnotherFile() throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        let named = fixture.root.appendingPathComponent("named.duckdb")
        try Data().write(to: picked)
        try Data().write(to: named)
        let moved = stored(named, allowing: named.path)
        fixture.bookmarkStore.save(try picked.bookmarkData(), for: moved.id)
        let vm = fixture.makeFormViewModel(editing: moved)
        #expect(!vm.duckDBAllowsFileAccess)
        #expect(!vm.canAllowDuckDBFileAccess)

        vm.handleDuckDBFilePicker(.success([named]))

        #expect(vm.canAllowDuckDBFileAccess)
        #expect(vm.applyingEdits(to: moved).additionalFields == [grant.fieldId: "false"])
    }
}
