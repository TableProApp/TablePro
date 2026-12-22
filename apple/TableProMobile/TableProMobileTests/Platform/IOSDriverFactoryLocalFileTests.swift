import Foundation
import TableProConnectionLibrary
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

@Suite("Driver factory with local database files")
struct IOSDriverFactoryLocalFileTests {
    private let root: URL
    private let documentsDirectory: URL
    private let bookmarkStore: FileBookmarkStore
    private let history: AppContainerHistory

    init() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("driver-factory-\(UUID().uuidString)", isDirectory: true)
        documentsDirectory = root
            .appendingPathComponent("Data/Application/\(UUID().uuidString)/Documents", isDirectory: true)
        try FileManager.default.createDirectory(at: documentsDirectory, withIntermediateDirectories: true)
        bookmarkStore = FileBookmarkStore(suiteName: "com.TablePro.tests.FactoryBookmarks.\(UUID().uuidString)")
        history = AppContainerHistory(suiteName: "com.TablePro.tests.FactoryContainers.\(UUID().uuidString)")
    }

    private var factory: IOSDriverFactory {
        IOSDriverFactory(
            bookmarkStore: bookmarkStore,
            localFiles: LocalDatabaseFileLocator(
                container: AppContainerPaths(documentsDirectory: documentsDirectory, history: history)
            )
        )
    }

    private func pathInContainer(_ containerId: String, _ fileName: String) -> String {
        documentsDirectory
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("\(containerId)/Documents/\(fileName)")
            .path
    }

    private func createSQLiteFile(_ fileName: String) async throws {
        let creator = SQLiteBackedDriver(
            source: .file(documentsDirectory.appendingPathComponent(fileName)),
            openMode: .createNew
        )
        try await creator.connect()
        try await creator.disconnect()
    }

    @Test("A connection restored with a path into this install's old container opens the file in Documents")
    func restoredPathOpens() async throws {
        try await createSQLiteFile("notes.db")
        let earlier = UUID().uuidString
        history.record(earlier)
        let connection = DatabaseConnection(type: .sqlite, port: 0, database: pathInContainer(earlier, "notes.db"))

        let driver = try factory.createDriver(for: connection, password: nil)
        try await driver.connect()
        try await driver.disconnect()
    }

    @Test("A path synced from another device never opens this device's file of the same name")
    func otherDevicePathDoesNotOpenLocalFile() async throws {
        try await createSQLiteFile("test.db")
        let connection = DatabaseConnection(
            type: .sqlite,
            port: 0,
            database: pathInContainer(UUID().uuidString, "test.db")
        )

        #expect(throws: LocalDatabaseFileError.unavailable(fileName: "test.db", reason: .notOnThisDevice)) {
            try factory.createDriver(for: connection, password: nil)
        }
    }

    @Test("A missing file in Documents is an error, and no empty database takes its place")
    func missingFileThrows() throws {
        let missing = documentsDirectory.appendingPathComponent("gone.db")
        let connection = DatabaseConnection(type: .sqlite, port: 0, database: missing.path)

        #expect(throws: LocalDatabaseFileError.unavailable(fileName: "gone.db", reason: .missing)) {
            try factory.createDriver(for: connection, password: nil)
        }
        #expect(!FileManager.default.fileExists(atPath: missing.path))
    }

    @Test("A bare file name is never looked up in Documents")
    func bareFileNameIsNotOnThisDevice() async throws {
        try await createSQLiteFile("notes.db")
        let connection = DatabaseConnection(type: .sqlite, port: 0, database: "notes.db")

        #expect(throws: LocalDatabaseFileError.unavailable(fileName: "notes.db", reason: .notOnThisDevice)) {
            try factory.createDriver(for: connection, password: nil)
        }
    }

    @Test("A Mac path is not on this device")
    func macPathThrows() {
        let connection = DatabaseConnection(type: .duckdb, port: 0, database: "/Users/mac/warehouse.duckdb")

        #expect(throws: LocalDatabaseFileError.unavailable(fileName: "warehouse.duckdb", reason: .notOnThisDevice)) {
            try factory.createDriver(for: connection, password: nil)
        }
    }

    @Test("A Mac connection's attached databases and extensions are not opened on iOS")
    func macOnlyFieldsAreNotOpened() async throws {
        try await createSQLiteFile("main.db")
        let connection = DatabaseConnection(
            type: .sqlite,
            port: 0,
            database: documentsDirectory.appendingPathComponent("main.db").path,
            additionalFields: [
                AttachedDatabaseList.fieldId: #"[{"name":"side","path":"/Users/mac/side.db"}]"#,
                LoadableExtensionList.fieldId: #"[{"path":"/opt/homebrew/lib/vec0.dylib"}]"#,
            ]
        )

        let driver = try factory.createDriver(for: connection, password: nil)
        try await driver.connect()
        let databases = try await driver.execute(query: "SELECT name FROM pragma_database_list ORDER BY seq").rows
        try await driver.disconnect()

        #expect(databases == [["main"]])
    }

    @Test("A bookmark left over from an earlier pick is ignored for a DuckDB file in Documents")
    func lingeringBookmarkIsIgnored() async throws {
        let file = documentsDirectory.appendingPathComponent("cube.duckdb")
        let creator = DuckDBBackedDriver(source: .file(file), openMode: .createNew)
        try await creator.connect()
        try await creator.disconnect()
        let connection = DatabaseConnection(type: .duckdb, port: 0, database: file.path)
        bookmarkStore.save(Data("not a bookmark".utf8), for: connection.id)

        let driver = try factory.createDriver(for: connection, password: nil)
        try await driver.connect()
        try await driver.disconnect()
    }

    // MARK: - DuckDB file access

    private func createDuckDBFile(_ url: URL) async throws {
        let creator = DuckDBBackedDriver(source: .file(url), openMode: .createNew)
        try await creator.connect()
        try await creator.disconnect()
    }

    private func readsAnotherFile(_ connection: DatabaseConnection) async throws -> Bool {
        let csv = root.appendingPathComponent("data.csv")
        try "a\n1\n".write(to: csv, atomically: true, encoding: .utf8)
        let driver = try factory.createDriver(for: connection, password: nil)
        try await driver.connect()
        let rows = try? await driver.execute(query: "SELECT a FROM read_csv('\(csv.path)')").rows
        try await driver.disconnect()
        return rows == [["1"]]
    }

    @Test("A DuckDB connection in a mode the plugin does not know opens no file", arguments: ["local ", "Local", "lakehouse"])
    func unknownModeOpensNoFile(mode: String) async throws {
        let file = documentsDirectory.appendingPathComponent("cube.duckdb")
        try await createDuckDBFile(file)
        let connection = DatabaseConnection(
            type: .duckdb, port: 0, database: file.path, additionalFields: ["duckdbMode": mode]
        )

        #expect(throws: ConnectionError.connectionTypeNotSupported(mode)) {
            try factory.createDriver(for: connection, password: nil)
        }
        #expect(IOSDriverFactory.refusal(for: connection) == .connectionTypeNotSupported(mode))
    }

    @Test("A Remote or MotherDuck connection opens neither its file nor a server here", arguments: [
        ("remote", "Remote (Quack, experimental)"), ("motherduck", "MotherDuck")
    ])
    func serverModeOpensNoFile(mode: String, shown: String) async throws {
        let file = documentsDirectory.appendingPathComponent("cube.duckdb")
        try await createDuckDBFile(file)
        let connection = DatabaseConnection(
            type: .duckdb, port: 0, database: file.path, additionalFields: ["duckdbMode": mode]
        )

        #expect(IOSDriverFactory.refusal(for: connection) == .connectionTypeNotSupported(shown))
        #expect(MacOnlyConnection.isMacOnly(connection))
        #expect(throws: ConnectionError.connectionTypeNotSupported(shown)) {
            try factory.createDriver(for: connection, password: nil)
        }
    }

    @Test("A DuckDB connection with no mode, or an empty one, opens its file", arguments: [nil, "", "local"] as [String?])
    func localModeIsNotRefused(mode: String?) {
        let connection = DatabaseConnection(
            type: .duckdb, port: 0, database: "/data/cube.duckdb",
            additionalFields: mode.map { ["duckdbMode": $0] } ?? [:]
        )
        #expect(IOSDriverFactory.refusal(for: connection) == nil)
    }

    @Test("SQL reaches another file only on the file access was given for")
    func accessIsForOneFile() async throws {
        let file = documentsDirectory.appendingPathComponent("cube.duckdb")
        try await createDuckDBFile(file)
        let grant = FileBoundGrant.duckDBFileAccess
        func connection(_ fields: [String: String]) -> DatabaseConnection {
            DatabaseConnection(type: .duckdb, port: 0, database: file.path, additionalFields: fields)
        }

        #expect(try await readsAnotherFile(connection(grant.setting(true, for: file.path, in: [:]))))
        #expect(try await !readsAnotherFile(connection(grant.setting(true, for: "/data/other.duckdb", in: [:]))))
        #expect(try await !readsAnotherFile(connection([grant.fieldId: "true"])))
    }

    // MARK: - DuckDB bookmarks

    private func allowing(_ url: URL) -> DatabaseConnection {
        DatabaseConnection(
            type: .duckdb, port: 0, database: url.path,
            additionalFields: FileBoundGrant.duckDBFileAccess.setting(true, for: url.path, in: [:])
        )
    }

    @Test("A connection moved to another file asks for that one and never opens the file picked before")
    func movedConnectionDoesNotOpenTheOldFile() async throws {
        let picked = root.appendingPathComponent("picked.duckdb")
        try await createDuckDBFile(picked)
        let bound = allowing(root.appendingPathComponent("named.duckdb"))
        let earlier = allowing(root.appendingPathComponent("named.duckdb"))
        bookmarkStore.save(try picked.bookmarkData(), for: bound.id, chosenAs: picked.path)
        bookmarkStore.save(try picked.bookmarkData(), for: earlier.id)

        for connection in [bound, earlier] {
            #expect(throws: LocalDatabaseFileError.unavailable(fileName: "named.duckdb", reason: .chosenForAnotherFile)) {
                try factory.createDriver(for: connection, password: nil)
            }
            #expect(bookmarkStore.bookmark(for: connection.id) != nil)
        }
    }

    @Test("A connection moved to a file the app can open by itself still asks for it, and never opens it with the access")
    func movedConnectionDoesNotOpenAnOpenableFile() async throws {
        let picked = root.appendingPathComponent("picked.duckdb")
        let named = root.appendingPathComponent("named.duckdb")
        try await createDuckDBFile(picked)
        try await createDuckDBFile(named)
        let moved = allowing(named)
        bookmarkStore.save(try picked.bookmarkData(), for: moved.id, chosenAs: picked.path)

        #expect(throws: LocalDatabaseFileError.unavailable(fileName: "named.duckdb", reason: .chosenForAnotherFile)) {
            try factory.createDriver(for: moved, password: nil)
        }
    }

    @Test("A relative path, or one spelled with other characters, is not the file a bookmark was chosen for")
    func bookmarkPathComparesBytes() async throws {
        let directory = root.appendingPathComponent("caf\u{E9}", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let picked = directory.appendingPathComponent("cube.duckdb")
        try await createDuckDBFile(picked)
        let relative = String(picked.path.dropFirst())
        let composed = picked.path.precomposedStringWithCanonicalMapping
        let respelled = composed.utf8.elementsEqual(picked.path.utf8)
            ? picked.path.decomposedStringWithCanonicalMapping : composed
        for storedPath in [relative, respelled] {
            let connection = DatabaseConnection(type: .duckdb, port: 0, database: storedPath)
            bookmarkStore.save(try picked.bookmarkData(), for: connection.id, chosenAs: picked.path)
            #expect(throws: LocalDatabaseFileError.self, "\(storedPath)") {
                try factory.createDriver(for: connection, password: nil)
            }
        }
    }

    @Test("A picked file renamed on this device still opens, with its access, each time")
    func renamedFileKeepsOpening() async throws {
        let picked = root.appendingPathComponent("picked.duckdb")
        try await createDuckDBFile(picked)
        let connection = allowing(picked)
        let earlier = allowing(picked)
        bookmarkStore.save(try picked.bookmarkData(), for: connection.id, chosenAs: picked.path)
        bookmarkStore.save(try picked.bookmarkData(), for: earlier.id)
        try FileManager.default.moveItem(at: picked, to: root.appendingPathComponent("renamed.duckdb"))

        for opened in [connection, earlier, connection, earlier] {
            #expect(try await readsAnotherFile(opened))
        }
    }
}
