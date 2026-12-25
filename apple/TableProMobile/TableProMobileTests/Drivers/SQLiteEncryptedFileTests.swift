import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct SQLiteEncryptedFileTests {
    private let documents: URL

    init() throws {
        documents = FileManager.default.temporaryDirectory
            .appendingPathComponent("sqlite-encrypted-\(UUID().uuidString)/Documents", isDirectory: true)
        try FileManager.default.createDirectory(at: documents, withIntermediateDirectories: true)
    }

    private func file(_ name: String) -> URL { documents.appendingPathComponent(name) }

    private func makeDatabase(_ name: String, key: String) async throws {
        let creator = SQLiteBackedDriver(source: .file(file(name)), openMode: .createNew, encryptionKey: key)
        try await creator.connect()
        _ = try await creator.execute(query: "CREATE TABLE notes (body TEXT)")
        _ = try await creator.execute(query: "INSERT INTO notes VALUES ('kept')")
        try await creator.disconnect()
    }

    private func body(_ driver: any DatabaseDriver) async throws -> String? {
        try await driver.execute(query: "SELECT body FROM notes").rows.first?.first ?? nil
    }

    private func isEncrypted(_ url: URL) throws -> Bool {
        try !Data(contentsOf: url).starts(with: Data("SQLite format 3".utf8))
    }

    private func manager(_ store: EphemeralSecureStore) -> ConnectionManager {
        let history = AppContainerHistory(suiteName: "com.TablePro.tests.EncryptedContainers.\(UUID().uuidString)")
        let factory = IOSDriverFactory(
            bookmarkStore: FileBookmarkStore(suiteName: "com.TablePro.tests.EncryptedBookmarks.\(UUID().uuidString)"),
            localFiles: LocalDatabaseFileLocator(
                container: AppContainerPaths(documentsDirectory: documents, history: history)
            )
        )
        return ConnectionManager(driverFactory: factory, secureStore: store)
    }

    private func account(_ connection: DatabaseConnection) -> String {
        ConnectionSecretKind.password.account(for: connection.id)
    }

    @Test("A wrong key is asked for again with the reason, and only the one that opens the file is kept")
    func asksUntilTheFileOpens() async throws {
        try await makeDatabase("app.db", key: "it's secret")
        #expect(try isEncrypted(file("app.db")))
        let connection = DatabaseConnection(type: .sqlite, port: 0, database: file("app.db").path)
        let store = EphemeralSecureStore([account(connection): "stale"])
        let prompter = KeyPrompter(["wrong", "it's secret"])
        let manager = manager(store)

        let session = try await manager.connect(connection, prompter: prompter)
        #expect(try await body(session.driver) == "kept")
        #expect(prompter.asked.map(\.fileName) == ["app.db", "app.db"])
        #expect(prompter.asked.allSatisfy { $0.reason.contains("does not open this file") })
        #expect(try store.retrieve(forKey: account(connection)) == "it's secret")
        await manager.disconnect(connection.id)

        let again = KeyPrompter([])
        _ = try await manager.connect(connection, prompter: again)
        #expect(again.asked.isEmpty)
        await manager.disconnect(connection.id)
    }

    @Test("Turning the question down keeps the saved key and says why the file did not open")
    func declining() async throws {
        try await makeDatabase("app.db", key: "secret")
        let connection = DatabaseConnection(type: .sqlite, port: 0, database: file("app.db").path)
        let store = EphemeralSecureStore([account(connection): "stale"])
        let error = await #expect(throws: SQLitePluginError.self) {
            _ = try await manager(store).connect(connection, prompter: KeyPrompter([]))
        }
        #expect(error?.localizedDescription.contains("key") == true)
        #expect(try store.retrieve(forKey: account(connection)) == "stale")
    }

    // A Shortcut has no one to ask.
    @Test("With nobody to ask, the error says the file needs its key")
    func withoutAPrompter() async throws {
        try await makeDatabase("app.db", key: "secret")
        let connection = DatabaseConnection(type: .sqlite, port: 0, database: file("app.db").path)
        let error = await #expect(throws: SQLitePluginError.self) {
            _ = try await manager(EphemeralSecureStore()).connect(connection, prompter: nil)
        }
        #expect(error?.localizedDescription.contains("enter its encryption key") == true)
    }

    @Test("A transfer reads an encrypted file, over a second reader and over a snapshot that is encrypted too")
    func transfers() async throws {
        for (journal, expected) in [("wal", SQLiteAccess.readOnly), ("delete", .snapshot)] {
            let name = "\(journal).db"
            try await makeDatabase(name, key: "secret")
            let driver = SQLiteBackedDriver(source: .file(file(name)), encryptionKey: "secret")
            try await driver.connect()
            _ = try await driver.execute(query: "PRAGMA journal_mode = \(journal)")
            let reader = try #require(try await driver.openTransferDriver() as? SQLiteBackedDriver)
            #expect(reader !== driver, "\(expected)")
            #expect(try await body(reader) == "kept")
            if expected == .snapshot {
                let copy = try #require(
                    try await reader.execute(query: "PRAGMA database_list").rows.first?.last ?? nil
                )
                #expect(try isEncrypted(URL(fileURLWithPath: copy)))
            }
            try await reader.disconnect()
            try await driver.disconnect()
        }
    }

    @Test("A new file with a key is encrypted, and a plain file opens with a key it does not need")
    func plainFiles() async throws {
        try await makeDatabase("plain.db", key: "")
        #expect(try !isEncrypted(file("plain.db")))
        let driver = SQLiteBackedDriver(source: .file(file("plain.db")), encryptionKey: "secret")
        try await driver.connect()
        #expect(try await body(driver) == "kept")
        #expect(driver.openingWarning?.contains("not encrypted") == true)
        try await driver.disconnect()

        // The form creates the file first and opens it with the key after.
        try await DriverDatabaseFileCreator().createDatabase(at: file("new.db"), type: .sqlite)
        let new = SQLiteBackedDriver(source: .file(file("new.db")), encryptionKey: "secret")
        try await new.connect()
        _ = try await new.execute(query: "CREATE TABLE notes (body TEXT)")
        #expect(new.openingWarning == nil)
        try await new.disconnect()
        #expect(try isEncrypted(file("new.db")))
    }
}

@MainActor
private final class KeyPrompter: ConnectionPrompter {
    private var answers: [String]
    private(set) var asked: [(fileName: String, reason: String)] = []

    init(_ answers: [String]) { self.answers = answers }

    func confirm(_ question: ConnectionQuestion) async -> Bool { false }

    func encryptionKey(forFile fileName: String, reason: String) async -> String? {
        asked.append((fileName, reason))
        return answers.isEmpty ? nil : answers.removeFirst()
    }
}
