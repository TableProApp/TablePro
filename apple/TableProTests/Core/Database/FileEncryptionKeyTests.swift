//
//  FileEncryptionKeyTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private struct RefusedFile: PluginDriverError {
    var pluginErrorMessage = "The encryption key does not open this file."
    var pluginSqlState: String? = "28000"
}

private struct SSHRefusal: LocalizedError {
    var errorDescription: String? { "SSH authentication failed" }
}

// Runs what the app sends the server in a shell here, with the system's sqlite3 as the server's.
private struct LocalShell: RemoteSnapshotSession {
    func exists(_ path: String, deadline: ConnectionDeadline) throws -> Bool { FileManager.default.fileExists(atPath: path) }

    func runRemoteCommand(_ command: String, deadline: ConnectionDeadline) throws -> RemoteCommandResult {
        let shell = Process()
        let output = Pipe()
        let errors = Pipe()
        shell.executableURL = URL(fileURLWithPath: "/bin/sh")
        shell.arguments = ["-c", command]
        shell.standardOutput = output
        shell.standardError = errors
        try shell.run()
        let text = [output, errors].map { String(decoding: $0.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self) }
        shell.waitUntilExit()
        return RemoteCommandResult(
            exitStatus: shell.terminationStatus, standardOutput: text[0], standardError: text[1], exitSignal: nil
        )
    }

    func download(
        remotePath: String,
        to localURL: URL,
        deadline: ConnectionDeadline,
        progress: (@Sendable (UInt64, UInt64) -> Void)?,
        isCancelled: @escaping @Sendable () -> Bool
    ) throws -> (bytes: UInt64, sha256: String) { (0, "") }

    func remove(_ path: String, deadline: ConnectionDeadline) {}
}

// The connection's password is the key of an encrypted file.
@MainActor
struct FileEncryptionKeyTests {
    private func traits(_ type: DatabaseType) -> ConnectionTypeTraits {
        ConnectionTypeTraits.live(for: type, pluginManager: .shared)
    }

    private func showsPassword(_ type: DatabaseType) -> Bool {
        ConnectionEditorEngine.layout(ConnectionDraft.new(type: type, traits: traits(type)), traits(type), EditorContext())
            .contains(.builtIn(.password))
    }

    @Test("The form shows a key for SQLite, and none for a file type that cannot be encrypted")
    func formRow() {
        #expect(showsPassword(.sqlite))
        #expect(!showsPassword(.duckdb))
        #expect(!showsPassword(.beancount))
    }

    @Test("Saving writes the key as the connection's password, and an emptied field deletes it")
    func savedAsThePassword() {
        var draft = ConnectionDraft.new(type: .sqlite, traits: traits(.sqlite))
        draft.credentials.password = "secret"
        let written = ConnectionEditorEngine.secretPlan(draft, traits(.sqlite), originalTraits: nil, EditorContext())
        #expect(written.disposition(of: .password) == .write("secret"))

        draft.credentials.password = ""
        draft.credentials.storedPasswordState = .stored
        let cleared = ConnectionEditorEngine.secretPlan(draft, traits(.sqlite), originalTraits: nil, EditorContext())
        #expect(cleared.disposition(of: .password) == .delete)
    }

    // A server's password would otherwise encrypt the new file the form names.
    @Test("Changing a server connection to SQLite does not carry its password over as a key")
    func retypeDropsThePassword() {
        var draft = ConnectionDraft.new(type: .mysql, traits: traits(.mysql))
        draft.credentials.password = "server"
        draft.credentials.passwordSource = .env(variable: "DB_PASSWORD")
        let retyped = draft.retyped(to: traits(.sqlite), from: traits(.mysql))
        #expect(retyped.result.credentials.password.isEmpty)
        #expect(retyped.result.credentials.passwordSource == nil)
        #expect(retyped.dropped.contains("Password Source"))
    }

    @Test("Changing a SQLite connection to a server does not send the file's key there")
    func retypeKeepsTheKeyHome() {
        var draft = ConnectionDraft.new(type: .sqlite, traits: traits(.sqlite))
        draft.credentials.password = "file key"
        #expect(draft.retyped(to: traits(.mysql), from: traits(.sqlite)).result.credentials.password.isEmpty)
    }

    @Test("A reconnect asks for the key again once the file has another one, and never with nobody there")
    func reconnectAsksForTheNewKey() async {
        let session = ConnectionSession(connection: DatabaseConnection(name: "Notes", type: .sqlite))
        func resolve(_ answer: PasswordPromptAnswer?, attended: Bool = true) async -> DatabaseManager.ReconnectCredentialResolution {
            await DatabaseManager.shared.reconnectCredentialResolution(
                for: session, error: RefusedFile(), currentPassword: "old", allowsCredentialPrompt: attended,
                askForFileKey: { _, _ in answer }
            )
        }
        let answer = PasswordPromptAnswer(password: "new", remember: false)
        #expect(await resolve(answer) == .retry("new"))
        #expect(await resolve(nil) == .abort)
        #expect(await resolve(answer, attended: false) == .fail)
    }

    @Test("Only the driver's own refusal asks for a key, not a refused SSH sign-in on the way to the file")
    func whatAsksForAKey() {
        #expect(ConnectionFailureClassifier.isFileKeyRefusal(RefusedFile()))
        #expect(!ConnectionFailureClassifier.isFileKeyRefusal(RefusedFile(pluginSqlState: nil)))
        #expect(!ConnectionFailureClassifier.isFileKeyRefusal(SSHRefusal()))
    }

    @Test("The server's sqlite3 takes no snapshot of an encrypted file, so its bytes are copied")
    func encryptedFileOnAServer() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let encrypted = directory.appendingPathComponent("it's encrypted.db").path
        let plain = directory.appendingPathComponent("plain.db").path
        FileManager.default.createFile(atPath: encrypted, contents: Data((0..<8_192).map { UInt8(truncatingIfNeeded: $0 &* 31 &+ 7) }))
        let deadline = ConnectionDeadline(configuredSeconds: 60)
        _ = try LocalShell().runRemoteCommand("/usr/bin/sqlite3 '\(plain)' 'CREATE TABLE t (id)'", deadline: deadline)

        func reads(_ path: String) throws -> Bool {
            try RemoteDatabaseFileTransfer.serverReads(path, with: "/usr/bin/sqlite3", on: LocalShell(), deadline: deadline)
        }
        #expect(try !reads(encrypted))
        #expect(try reads(plain))
        #expect(try reads(directory.appendingPathComponent("missing.db").path))
    }

    @Test("The prompt names the connection and says why it asks")
    func prompt() {
        let request = PasswordPromptHelper.fileKeyRequest(connectionName: "Notes", refusal: "Why", offersRemember: true)
        #expect(request.title.contains("Notes"))
        #expect(request.message == "Why")
        #expect(request.fields.map(\.isSecure) == [true])
        #expect(request.rememberTitle != nil)
        #expect(PasswordPromptHelper.fileKeyRequest(connectionName: "Notes", refusal: "", offersRemember: false).rememberTitle == nil)
    }
}
