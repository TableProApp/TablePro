import Foundation
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import TableProTestSupport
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
        #expect(vm.buildConnection().name == String(localized: "In-Memory Database"))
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

    // MARK: - Connection Type and moved files

    @Test("A Remote or MotherDuck connection creates no file on Test or Save", arguments: ["remote", "motherduck"])
    func serverModeCreatesNoFile(mode: String) async throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        let remote = DatabaseConnection(
            name: "Cube", type: .duckdb, port: 0, database: file.path, additionalFields: ["duckdbMode": mode]
        )
        let state = fixture.makeState(syncEnabled: false)
        #expect(state.addConnection(remote))
        let creator = RecordingFileCreator()
        let vm = ConnectionFormViewModel(
            editing: remote, localFiles: fixture.localFiles, fileCreator: creator, bookmarkStore: fixture.bookmarkStore
        )
        #expect(vm.duckDBConnectionTypeRefusal != nil)
        vm.newDatabaseName = "new"
        vm.createNewDatabase()
        let before = state.connections.first { $0.id == remote.id }

        await vm.testConnection(appState: state)
        let saved = await vm.save(appState: state, secureStore: MockSecureStore())

        #expect(vm.testResult?.success == false)
        #expect(saved == nil)
        #expect(vm.saveFailure == .fileMoved)
        #expect(creator.createdFiles.isEmpty)
        #expect(state.connections.first { $0.id == remote.id } == before)
    }

    @Test("A Remote connection saves its other edits and keeps its mode and file")
    func serverModeKeepsItsFile() async throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        let remote = DatabaseConnection(
            name: "Cube", type: .duckdb, port: 0, database: file.path, additionalFields: ["duckdbMode": "remote"]
        )
        let state = fixture.makeState(syncEnabled: false)
        #expect(state.addConnection(remote))
        let vm = fixture.makeFormViewModel(editing: remote)
        #expect(vm.canSave)
        vm.name = "Renamed"

        _ = try #require(await vm.save(appState: state, secureStore: MockSecureStore()))

        let saved = try #require(state.connections.first { $0.id == remote.id })
        #expect(saved.name == "Renamed")
        #expect(saved.database == file.path)
        #expect(saved.additionalFields["duckdbMode"] == "remote")
    }

    @Test("A Remote connection switched to SQLite and back keeps its file, so its other edits save")
    func serverModeKeepsItsFileAcrossATypeSwitch() async throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        let remote = DatabaseConnection(
            name: "Cube", type: .duckdb, port: 0, database: file.path, additionalFields: ["duckdbMode": "remote"]
        )
        let state = fixture.makeState(syncEnabled: false)
        #expect(state.addConnection(remote))
        let vm = fixture.makeFormViewModel(editing: remote)
        vm.type = .sqlite
        vm.type = .duckdb
        vm.name = "Renamed"

        _ = try #require(await vm.save(appState: state, secureStore: MockSecureStore()))

        let saved = try #require(state.connections.first { $0.id == remote.id })
        #expect(saved.name == "Renamed")
        #expect(saved.database == file.path)
    }

    @Test("A switch flipped for a file the connection no longer opens is refused, and the record stays as stored", arguments: [
        "moved", "remote"
    ])
    func switchForAMovedFileIsRefused(change: String) async throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        let opened = stored(file, allowing: nil)
        let state = fixture.makeState(syncEnabled: false)
        #expect(state.addConnection(opened))
        let vm = fixture.makeFormViewModel(editing: opened)
        vm.duckDBAllowsFileAccess = true
        state.mutateConnection(opened.id) { record in
            if change == "moved" {
                record.database = "/data/other.duckdb"
                record.additionalFields = grant.setting(true, for: "/data/other.duckdb", in: [:])
            } else {
                record.additionalFields["duckdbMode"] = "remote"
            }
        }
        let before = state.connections.first { $0.id == opened.id }

        let saved = await vm.save(appState: state, secureStore: MockSecureStore())

        #expect(saved == nil)
        #expect(vm.saveFailure == .fileMoved)
        #expect(state.connections.first { $0.id == opened.id } == before)
    }

    @Test("A SQLite form retyped to DuckDB with a file is refused once another device made the record Remote")
    func retypedFormOverARemoteRecordIsRefused() async throws {
        let fixture = try AppStateFixture()
        let sqlite = DatabaseConnection(
            name: "Cube", type: .sqlite, port: 0, database: fixture.documentsFile("cube.sqlite").path
        )
        let state = fixture.makeState(syncEnabled: false)
        #expect(state.addConnection(sqlite))
        let vm = fixture.makeFormViewModel(editing: sqlite)
        vm.type = .duckdb
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        vm.handleDuckDBFilePicker(.success([picked]))
        state.mutateConnection(sqlite.id) { record in
            record.type = .duckdb
            record.database = "/data/remote.duckdb"
            record.additionalFields["duckdbMode"] = "remote"
        }
        let before = state.connections.first { $0.id == sqlite.id }

        let saved = await vm.save(appState: state, secureStore: MockSecureStore())

        #expect(saved == nil)
        #expect(vm.saveFailure == .fileMoved)
        #expect(state.connections.first { $0.id == sqlite.id } == before)
        #expect(fixture.bookmarkStore.choice(for: sqlite.id) == nil)
    }

    @Test("A file chosen here is refused once another device made the record Remote, even with that file kept")
    func fileChosenForARemoteRecordIsRefused() async throws {
        let fixture = try AppStateFixture()
        let opened = stored(fixture.documentsFile("cube.duckdb"), allowing: nil)
        let state = fixture.makeState(syncEnabled: false)
        #expect(state.addConnection(opened))
        let vm = fixture.makeFormViewModel(editing: opened)
        let chosen = fixture.root.appendingPathComponent("chosen.duckdb")
        try Data().write(to: chosen)
        vm.handleDuckDBFilePicker(.success([chosen]))
        state.mutateConnection(opened.id) { record in
            record.database = chosen.path
            record.additionalFields["duckdbMode"] = "remote"
        }
        let before = state.connections.first { $0.id == opened.id }

        let saved = await vm.save(appState: state, secureStore: MockSecureStore())

        #expect(saved == nil)
        #expect(vm.saveFailure == .fileMoved)
        #expect(state.connections.first { $0.id == opened.id } == before)
    }

    @Test("A file picked again at the same path is a change that Cancel asks about")
    func samePathPickIsAChange() throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        let vm = fixture.makeFormViewModel(
            editing: DatabaseConnection(name: "Cube", type: .duckdb, port: 0, database: picked.path)
        )
        #expect(!vm.hasChanges)

        vm.handleDuckDBFilePicker(.success([picked]))

        #expect(vm.hasChanges)
    }

    @Test("Another file picked at the same path redials every window, a rename does not")
    func replacedBookmarkRedials() async throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        let state = fixture.makeState(syncEnabled: false)
        let adding = fixture.makeFormViewModel()
        adding.type = .duckdb
        adding.handleDuckDBFilePicker(.success([picked]))
        let id = try #require(await adding.save(appState: state, secureStore: MockSecureStore()))

        let renaming = fixture.makeFormViewModel(editing: try #require(state.connections.first { $0.id == id }))
        renaming.name = "Renamed"
        _ = try #require(await renaming.save(appState: state, secureStore: MockSecureStore()))

        try FileManager.default.removeItem(at: picked)
        try Data("other".utf8).write(to: picked)
        let current = try #require(state.connections.first { $0.id == id })
        let repicking = fixture.makeFormViewModel(editing: current)
        repicking.handleDuckDBFilePicker(.success([picked]))
        #expect(repicking.redialsAfterSave(over: current))
        _ = try #require(await repicking.save(appState: state, secureStore: MockSecureStore()))

        try await waitUntil { state.redialRequests[id] != nil }
        #expect(state.redialRequests[id] == 1)
    }

    @Test("Another file picked at the same path starts with access off, and saves it off")
    func replacementTurnsAccessOff() async throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        let state = fixture.makeState(syncEnabled: false)
        let adding = fixture.makeFormViewModel()
        adding.type = .duckdb
        adding.handleDuckDBFilePicker(.success([picked]))
        adding.duckDBAllowsFileAccess = true
        let id = try #require(await adding.save(appState: state, secureStore: MockSecureStore()))

        try FileManager.default.removeItem(at: picked)
        try Data("other".utf8).write(to: picked)
        let repicking = fixture.makeFormViewModel(editing: try #require(state.connections.first { $0.id == id }))
        #expect(repicking.duckDBAllowsFileAccess)
        repicking.handleDuckDBFilePicker(.success([picked]))
        #expect(!repicking.duckDBAllowsFileAccess)
        _ = try #require(await repicking.save(appState: state, secureStore: MockSecureStore()))

        #expect(state.connections.first { $0.id == id }?.allowsDuckDBFileAccess == false)
    }

    @Test("A pick at the old path, saved after another window moved the connection, opens the picked file")
    func stalePickOpensThePickedFile() async throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        let moved = fixture.root.appendingPathComponent("moved.duckdb")
        try Data().write(to: picked)
        try Data().write(to: moved)
        let state = fixture.makeState(syncEnabled: false)
        let adding = fixture.makeFormViewModel()
        adding.type = .duckdb
        adding.handleDuckDBFilePicker(.success([picked]))
        let id = try #require(await adding.save(appState: state, secureStore: MockSecureStore()))
        let stale = fixture.makeFormViewModel(editing: try #require(state.connections.first { $0.id == id }))
        let moving = fixture.makeFormViewModel(editing: try #require(state.connections.first { $0.id == id }))
        moving.handleDuckDBFilePicker(.success([moved]))
        _ = try #require(await moving.save(appState: state, secureStore: MockSecureStore()))
        let choice = fixture.bookmarkStore.choice(for: id)

        try FileManager.default.removeItem(at: picked)
        try Data("other".utf8).write(to: picked)
        stale.handleDuckDBFilePicker(.success([picked]))
        let current = try #require(state.connections.first { $0.id == id })
        #expect(stale.redialsAfterSave(over: current))
        try await waitUntil { state.redialRequests[id] == 1 }
        _ = try #require(await stale.save(appState: state, secureStore: MockSecureStore()))

        #expect(state.connections.first { $0.id == id }?.database == picked.path)
        #expect(fixture.bookmarkStore.choice(for: id) != choice)
        #expect(fixture.bookmarkStore.choice(for: id)?.chosenPath == picked.path)
        try await waitUntil { state.redialRequests[id] == 2 }
    }

    @Test("A pick at the same path is refused once another window made the record a SQLite one, and nothing is saved")
    func samePathPickOverARetypedRecordIsRefused() async throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        let state = fixture.makeState(syncEnabled: false)
        let adding = fixture.makeFormViewModel()
        adding.type = .duckdb
        adding.handleDuckDBFilePicker(.success([picked]))
        let id = try #require(await adding.save(appState: state, secureStore: MockSecureStore()))
        let choice = fixture.bookmarkStore.choice(for: id)
        let stale = fixture.makeFormViewModel(editing: try #require(state.connections.first { $0.id == id }))
        try FileManager.default.removeItem(at: picked)
        try Data("other".utf8).write(to: picked)
        stale.handleDuckDBFilePicker(.success([picked]))
        state.mutateConnection(id) { record in
            record.type = .sqlite
            record.database = fixture.documentsFile("moved.sqlite").path
        }
        let before = state.connections.first { $0.id == id }

        let saved = await stale.save(appState: state, secureStore: MockSecureStore())

        #expect(saved == nil)
        #expect(stale.saveFailure == .fileMoved)
        #expect(state.connections.first { $0.id == id } == before)
        #expect(fixture.bookmarkStore.choice(for: id) == choice)
    }

    @Test("A Documents file picked again at the same path redials every window")
    func samePathDocumentsPickRedials() async throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        try Data().write(to: file)
        let state = fixture.makeState(syncEnabled: false)
        let opened = stored(file, allowing: nil)
        #expect(state.addConnection(opened))
        let vm = fixture.makeFormViewModel(editing: opened)

        vm.handleDuckDBFilePicker(.success([file]))
        let current = try #require(state.connections.first { $0.id == opened.id })
        #expect(vm.redialsAfterSave(over: current))
        _ = try #require(await vm.save(appState: state, secureStore: MockSecureStore()))

        try await waitUntil { state.redialRequests[opened.id] != nil }
        #expect(state.redialRequests[opened.id] == 1)
    }

    @Test("A Documents file picked again at the path the form holds starts with file access off")
    func samePathDocumentsReplacementStartsOff() throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        try Data().write(to: file)
        let vm = fixture.makeFormViewModel(editing: stored(file, allowing: file.path))
        #expect(vm.duckDBAllowsFileAccess)

        vm.handleDuckDBFilePicker(.success([file]))

        #expect(!vm.duckDBAllowsFileAccess)
    }

    @Test("A file picked at the same path after another window gave that path access saves the replacement with access off")
    func replacementUnderAGrantGivenMeanwhileStartsOff() async throws {
        let fixture = try AppStateFixture()
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        let state = fixture.makeState(syncEnabled: false)
        let adding = fixture.makeFormViewModel()
        adding.type = .duckdb
        adding.handleDuckDBFilePicker(.success([picked]))
        let id = try #require(await adding.save(appState: state, secureStore: MockSecureStore()))
        let stale = fixture.makeFormViewModel(editing: try #require(state.connections.first { $0.id == id }))
        #expect(!stale.duckDBAllowsFileAccess)
        state.mutateConnection(id) { record in
            record.additionalFields = FileBoundGrant.duckDBFileAccess.setting(
                true, for: picked.path, in: record.additionalFields
            )
        }

        try FileManager.default.removeItem(at: picked)
        try Data("other".utf8).write(to: picked)
        stale.handleDuckDBFilePicker(.success([picked]))
        _ = try #require(await stale.save(appState: state, secureStore: MockSecureStore()))

        #expect(state.connections.first { $0.id == id }?.allowsDuckDBFileAccess == false)
    }

    @Test("A new file made at the old name, saved after another window moved the connection, is the file it opens")
    func newFileAtTheOldNameIsAdopted() async throws {
        let fixture = try AppStateFixture()
        let missing = fixture.documentsFile("cube.duckdb")
        let state = fixture.makeState(syncEnabled: false)
        let opened = stored(missing, allowing: nil)
        #expect(state.addConnection(opened))
        let vm = fixture.makeFormViewModel(editing: opened)
        vm.newDatabaseName = "cube"
        vm.createNewDatabase()
        #expect(StoredFilePath.sameText(vm.database, missing.path))
        state.mutateConnection(opened.id) { $0.database = "/data/moved.duckdb" }

        _ = try #require(await vm.save(appState: state, secureStore: MockSecureStore()))

        let saved = try #require(state.connections.first { $0.id == opened.id })
        #expect(StoredFilePath.sameText(saved.database, missing.path))
        #expect(FileManager.default.fileExists(atPath: missing.path))
    }

    @Test("A SQLite record that kept a Remote DuckDB mode, retyped to DuckDB here, saves as a Local File one")
    func retypingDropsALeftoverMode() async throws {
        let fixture = try AppStateFixture()
        let sqlite = DatabaseConnection(
            name: "Cube", type: .sqlite, port: 0, database: fixture.documentsFile("cube.sqlite").path,
            additionalFields: ["duckdbMode": "remote"]
        )
        let state = fixture.makeState(syncEnabled: false)
        #expect(state.addConnection(sqlite))
        let vm = fixture.makeFormViewModel(editing: sqlite)
        vm.type = .duckdb
        let picked = fixture.root.appendingPathComponent("picked.duckdb")
        try Data().write(to: picked)
        vm.handleDuckDBFilePicker(.success([picked]))

        #expect(vm.duckDBConnectionTypeRefusal == nil)
        #expect(vm.canAllowDuckDBFileAccess)
        vm.duckDBAllowsFileAccess = true
        _ = try #require(await vm.save(appState: state, secureStore: MockSecureStore()))

        let saved = try #require(state.connections.first { $0.id == sqlite.id })
        #expect(saved.type == .duckdb)
        #expect(saved.additionalFields["duckdbMode"] == nil)
        #expect(saved.allowsDuckDBFileAccess)
    }

    @Test("Test Connection is refused on a form left on a file the connection no longer opens, and makes no bookmark", arguments: [
        "moved", "remote", "retyped"
    ])
    func testOnAMovedFileIsRefused(change: String) async throws {
        let fixture = try AppStateFixture()
        let file = fixture.documentsFile("cube.duckdb")
        try Data().write(to: file)
        let state = fixture.makeState(syncEnabled: false)
        let opened = stored(file, allowing: nil)
        #expect(state.addConnection(opened))
        let vm = fixture.makeFormViewModel(editing: opened)
        state.mutateConnection(opened.id) { record in
            switch change {
            case "moved": record.database = fixture.documentsFile("moved.duckdb").path
            case "remote": record.additionalFields["duckdbMode"] = "remote"
            default: record.type = .sqlite
            }
        }

        await vm.testConnection(appState: state)

        #expect(vm.testResult?.success == false, "\(change)")
        #expect(vm.testResult?.message == LibraryWriteFailure.fileMoved.message, "\(change)")
        #expect(fixture.bookmarkStore.choice(for: opened.id) == nil, "\(change)")
    }
}

nonisolated private final class RecordingFileCreator: LocalDatabaseFileCreating, @unchecked Sendable {
    private let lock = NSLock()
    private var created: [URL] = []

    var createdFiles: [URL] { lock.withLock { created } }

    func createDatabase(at url: URL, type: DatabaseType) async throws {
        lock.withLock { created.append(url) }
    }

    func removeDatabase(at url: URL) {}
}
