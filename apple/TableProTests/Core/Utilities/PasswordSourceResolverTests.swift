import Foundation
@testable import TablePro
import TableProPluginKit
import TableProProcess
import TableProTestSupport
import Testing

struct PasswordSourceResolverTests {
    @Test("Reads a password from a file")
    func fileHappyPath() async throws {
        let url = try makeTempFile(contents: "filesecret")
        defer { try? FileManager.default.removeItem(at: url) }
        let password = try await PasswordSourceResolver.resolve(.file(path: url.path))
        #expect(password == "filesecret")
    }

    @Test("Trims a trailing newline from file contents")
    func fileTrimsNewline() async throws {
        let url = try makeTempFile(contents: "filesecret\n")
        defer { try? FileManager.default.removeItem(at: url) }
        let password = try await PasswordSourceResolver.resolve(.file(path: url.path))
        #expect(password == "filesecret")
    }

    @Test("Expands a tilde in the file path")
    func fileExpandsTilde() async throws {
        let name = "tablepro_pwtest_\(UUID().uuidString).pw"
        let homeURL = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(name)
        try "tildesecret".write(to: homeURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: homeURL) }
        let password = try await PasswordSourceResolver.resolve(.file(path: "~/\(name)"))
        #expect(password == "tildesecret")
    }

    @Test("Throws when the file does not exist")
    func fileNotFound() async {
        await #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            try await PasswordSourceResolver.resolve(.file(path: "/nonexistent/tablepro/\(UUID().uuidString)"))
        }
    }

    @Test("Throws when the file is empty")
    func fileEmpty() async throws {
        let url = try makeTempFile(contents: "")
        defer { try? FileManager.default.removeItem(at: url) }
        await #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            try await PasswordSourceResolver.resolve(.file(path: url.path))
        }
    }

    @Test("Throws when the file holds only whitespace")
    func fileWhitespaceOnly() async throws {
        let url = try makeTempFile(contents: "   \n\t ")
        defer { try? FileManager.default.removeItem(at: url) }
        await #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            try await PasswordSourceResolver.resolve(.file(path: url.path))
        }
    }

    @Test("Resolves a file with loose permissions instead of refusing")
    func fileLoosePermissions() async throws {
        let url = try makeTempFile(contents: "loosesecret")
        defer { try? FileManager.default.removeItem(at: url) }
        try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: url.path)
        let password = try await PasswordSourceResolver.resolve(.file(path: url.path))
        #expect(password == "loosesecret")
    }

    @Test("Reads a password from an environment variable")
    func envHappyPath() async throws {
        let name = uniqueEnvName()
        let password = try await PasswordSourceResolver.resolve(.env(variable: name), environment: [name: "envsecret"])
        #expect(password == "envsecret")
    }

    @Test("Trims whitespace from an environment variable value")
    func envTrimsWhitespace() async throws {
        let name = uniqueEnvName()
        let password = try await PasswordSourceResolver.resolve(
            .env(variable: name),
            environment: [name: "  envsecret  "]
        )
        #expect(password == "envsecret")
    }

    @Test("Throws when the environment variable is not set")
    func envNotSet() async {
        let name = uniqueEnvName()
        await #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            try await PasswordSourceResolver.resolve(.env(variable: name))
        }
    }

    @Test("Throws when the environment variable is empty")
    func envEmpty() async {
        let name = uniqueEnvName()
        await #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            try await PasswordSourceResolver.resolve(.env(variable: name), environment: [name: ""])
        }
    }

    @Test("Reads a password from command stdout")
    func commandHappyPath() async throws {
        let password = try await PasswordSourceResolver.resolve(.command(shell: "printf 'cmdsecret'"))
        #expect(password == "cmdsecret")
    }

    @Test("Trims a trailing newline from command stdout")
    func commandTrimsNewline() async throws {
        let password = try await PasswordSourceResolver.resolve(.command(shell: "echo cmdsecret"))
        #expect(password == "cmdsecret")
    }

    @Test("Preserves interior spaces in command stdout")
    func commandPreservesSpaces() async throws {
        let password = try await PasswordSourceResolver.resolve(.command(shell: "printf 'a b c'"))
        #expect(password == "a b c")
    }

    @Test("Throws with exit code and stderr on non-zero exit")
    func commandNonZeroExit() async {
        do {
            _ = try await PasswordSourceResolver.resolveCommand(shell: "echo boom >&2; exit 7", timeoutSeconds: 30)
            Issue.record("Expected resolveCommand to throw")
        } catch let error as PasswordSourceResolver.ResolutionError {
            guard case let .commandFailed(exitCode, stderr) = error else {
                Issue.record("Expected commandFailed, got \(error)")
                return
            }
            #expect(exitCode == 7)
            #expect(stderr.contains("boom"))
        } catch {
            Issue.record("Unexpected error: \(error)")
        }
    }

    @Test("Throws when command produces empty stdout")
    func commandEmptyOutput() async {
        await #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            try await PasswordSourceResolver.resolve(.command(shell: "true"))
        }
    }

    @Test("Rejects command output containing a NUL byte")
    func commandRejectsNul() async {
        await #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            try await PasswordSourceResolver.resolve(.command(shell: "printf 'a\\000b'"))
        }
    }

    @Test("Throws when command output exceeds the size cap")
    func commandOutputTooLarge() async {
        do {
            _ = try await PasswordSourceResolver.resolveCommand(
                shell: "head -c 2000000 /dev/zero | tr '\\0' 'a'",
                timeoutSeconds: 30
            )
            Issue.record("Expected resolveCommand to reject oversized output")
        } catch let error as PasswordSourceResolver.ResolutionError {
            guard case .outputTooLarge = error else {
                Issue.record("Expected outputTooLarge, got \(error)")
                return
            }
        } catch {
            Issue.record("Unexpected error: \(error)")
        }
    }

    @Test("Times out a slow command")
    func commandTimesOut() async {
        let clock = ManualClock()
        let resolution = Task {
            try await PasswordSourceResolver.resolveCommand(shell: "sleep 5", timeoutSeconds: 1, clock: clock)
        }
        await clock.waitUntilSleeping()
        clock.advance(by: .seconds(1))
        do {
            _ = try await resolution.value
            Issue.record("Expected resolveCommand to time out")
        } catch let error as PasswordSourceResolver.ResolutionError {
            guard case .commandTimedOut = error else {
                Issue.record("Expected commandTimedOut, got \(error)")
                return
            }
        } catch {
            Issue.record("Unexpected error: \(error)")
        }
    }

    @Test("A command's result is reused for as long as it says, and run again after")
    func commandResultIsReusedForItsLifetime() async throws {
        let counter = FileManager.default.temporaryDirectory.appendingPathComponent("tablepro-runs-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: counter) }
        let clockStart = ContinuousClock.now
        let elapsed = LockedDuration()
        let cache = PasswordCommandCache(now: { clockStart + elapsed.value })
        let context = ConnectionScriptContext(
            connectionId: UUID(), connectionName: "c", host: "h", port: 1, user: "u", database: "d"
        )
        let source = PasswordSource.command(
            shell: "echo run >> '\(counter.path)'; wc -l < '\(counter.path)' | tr -d ' '",
            reuseSeconds: 60
        )

        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "1")
        elapsed.value = .seconds(59)
        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "1")
        elapsed.value = .seconds(61)
        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "2")
        cache.forget(connectionId: context.connectionId)
        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "3")

        let shorter = PasswordSource.command(
            shell: "echo run >> '\(counter.path)'; wc -l < '\(counter.path)' | tr -d ' '",
            reuseSeconds: 30
        )
        #expect(try await PasswordSourceResolver.resolve(shorter, for: context, cache: cache) == "4")
    }

    @MainActor
    @Test("A sign-in the server rejects, pooled ones included, drops the reused output")
    func rejectedSignInForgetsReusedOutput() async throws {
        let counter = FileManager.default.temporaryDirectory.appendingPathComponent("tablepro-runs-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: counter) }
        let connection = DatabaseConnection(name: "Pooled", host: "db.example.com", type: .mysql)
        let context = ConnectionScriptContext(connection: connection)
        let source = PasswordSource.command(
            shell: "echo run >> '\(counter.path)'; wc -l < '\(counter.path)' | tr -d ' '",
            reuseSeconds: 600
        )
        #expect(try await PasswordSourceResolver.resolve(source, for: context) == "1")
        #expect(try await PasswordSourceResolver.resolve(source, for: context) == "1")

        let adapter = PluginDriverAdapter(
            connection: connection,
            pluginDriver: RejectingPluginDriver(),
            deadline: ConnectionDeadline(configuredSeconds: 5),
            timeoutEndpoint: .database("db.example.com")
        )
        await #expect(throws: (any Error).self) {
            try await adapter.connect()
        }

        #expect(try await PasswordSourceResolver.resolve(source, for: context) == "2")
        PasswordCommandCache.shared.forget(connectionId: connection.id)
    }

    @Test("A test runs the command now, whatever output a connect is reusing")
    func testIgnoresTheReuseCache() async throws {
        let counter = FileManager.default.temporaryDirectory.appendingPathComponent("tablepro-runs-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: counter) }
        let cache = PasswordCommandCache()
        let context = ConnectionScriptContext(
            connectionId: UUID(), connectionName: "c", host: "h", port: 1, user: "u", database: "d"
        )
        let source = PasswordSource.command(
            shell: "echo run >> '\(counter.path)'; wc -l < '\(counter.path)' | tr -d ' '",
            reuseSeconds: 600
        )

        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "1")
        #expect(try await PasswordSourceResolver.test(source, for: context, leaseOwner: context.connectionId) == "2")
        #expect(try await PasswordSourceResolver.test(source, for: context, leaseOwner: context.connectionId) == "3")
        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "1")
    }

    @Test("A test fills in the connection's details like a connect does")
    func testFillsConnectionDetails() async throws {
        let context = ConnectionScriptContext(
            connectionId: UUID(), connectionName: "c", host: "db.example.com", port: 5432, user: "u", database: "d"
        )

        let output = try await PasswordSourceResolver.test(
            .command(shell: "echo {host}:$TABLEPRO_PORT"),
            for: context,
            leaseOwner: context.connectionId
        )

        #expect(output == "db.example.com:5432")
    }

    @Test("Without a lifetime the command runs on every connect")
    func commandWithoutLifetimeRunsEachTime() async throws {
        let counter = FileManager.default.temporaryDirectory.appendingPathComponent("tablepro-runs-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: counter) }
        let cache = PasswordCommandCache()
        let context = ConnectionScriptContext(
            connectionId: UUID(), connectionName: "c", host: "h", port: 1, user: "u", database: "d"
        )
        let source = PasswordSource.command(shell: "echo run >> '\(counter.path)'; wc -l < '\(counter.path)' | tr -d ' '")

        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "1")
        #expect(try await PasswordSourceResolver.resolve(source, for: context, cache: cache) == "2")
    }

    @Test("The password command runs under bash and reads the host from TABLEPRO_HOST, never as source")
    func commandRunsUnderBashWithTheHostFromItsVariable() async throws {
        let host = "db'$(echo injected)`echo injected`"
        let context = ConnectionScriptContext(
            connectionId: UUID(), connectionName: "c", host: host, port: 1, user: "u", database: "d"
        )

        let output = try await PasswordSourceResolver.resolve(
            .command(shell: #"[ "$BASH" = /bin/bash ] && printf '%s' {host}"#),
            for: context
        )

        #expect(output == host)
    }

    @Test("Large stdout drains in full while stderr is also draining")
    func drainsLargeStdoutWithoutTruncation() async throws {
        let shell = """
        head -c 300000 /dev/zero | tr '\\0' 'a'
        head -c 300000 /dev/zero | tr '\\0' 'b' >&2
        """
        let output = try await PasswordSourceResolver.resolveCommand(shell: shell, timeoutSeconds: 30)
        #expect(output.count == 300_000)
        #expect(output.allSatisfy { $0 == "a" })
    }

    // MARK: - Secret manager references

    @Test("Local sources run no tool")
    func localSourcesRunNoTool() throws {
        #expect(try PasswordSourceResolver.externalTool(for: .file(path: "~/x"), environment: [:]) == nil)
        #expect(try PasswordSourceResolver.externalTool(for: .env(variable: "X"), environment: [:]) == nil)
        #expect(try PasswordSourceResolver.externalTool(for: .command(shell: "echo hi"), environment: [:]) == nil)
    }

    @Test("A secret manager CLI runs with no shell, and a value that starts with a dash stays a value", arguments: [
        (
            PasswordSource.onePassword(reference: "--account=other"),
            "op",
            ["read", "--no-newline", "--", "--account=other"]
        ),
        (
            PasswordSource.vault(path: "-address=https://elsewhere.example", field: "password"),
            "vault",
            ["kv", "get", "-field=password", "--", "-address=https://elsewhere.example"]
        ),
        (
            PasswordSource.awsSecretsManager(secretId: "--profile=other", jsonKey: nil),
            "aws",
            ["secretsmanager", "get-secret-value", "--secret-id=--profile=other", "--query", "SecretString", "--output", "text"]
        )
    ] as [(PasswordSource, String, [String])])
    func secretManagerArguments(source: PasswordSource, tool: String, arguments: [String]) async throws {
        let tools = try FakeSecretTools()
        defer { tools.remove() }

        let command = try #require(try PasswordSourceResolver.externalTool(for: source, environment: tools.environment))
        #expect(command.executable.path == tools.path(of: tool))
        #expect(command.arguments == arguments)

        let output = try await PasswordSourceResolver.resolve(source, environment: tools.environment)
        #expect(output == arguments.map { "[\($0)]" }.joined())
    }

    // The AWS CLI would send the file's contents, or with version 1 the URL's response, as the secret ID.
    @Test("A secret ID the AWS CLI would read as a file or URL is refused before aws runs", arguments: [
        "file://~/.aws/credentials", "fileb:///tmp/key", "FILE://x", "http://169.254.169.254/latest/meta-data/",
        "https://example.com/secret", "HTTPS://x", "http://\u{0301}@169.254.169.254/latest/meta-data/", "file://\u{0301}x",
    ])
    func awsSecretIdLoadedFromFileOrURLIsRefused(secretId: String) async throws {
        let tools = try FakeSecretTools()
        defer { tools.remove() }
        let source = PasswordSource.awsSecretsManager(secretId: secretId, jsonKey: nil)

        #expect(throws: PasswordSourceResolver.ResolutionError.secretIdLoadedFromFileOrURL(secretId: secretId)) {
            _ = try PasswordSourceResolver.externalTool(for: source, environment: tools.environment)
        }
        await #expect(throws: PasswordSourceResolver.ResolutionError.secretIdLoadedFromFileOrURL(secretId: secretId)) {
            _ = try await PasswordSourceResolver.resolve(source, environment: tools.environment)
        }
    }

    @Test("A secret ARN reaches aws as it was typed")
    func awsSecretArnRuns() throws {
        let tools = try FakeSecretTools()
        defer { tools.remove() }
        let arn = "arn:aws:secretsmanager:us-east-1:123456789012:secret:prod/db-AbCdEf"

        let command = try #require(try PasswordSourceResolver.externalTool(
            for: .awsSecretsManager(secretId: arn, jsonKey: nil),
            environment: tools.environment
        ))

        #expect(command.arguments.contains("--secret-id=\(arn)"))
    }

    @Test("A 1Password reference with a quote and $(...) reaches op as it was typed")
    func onePasswordReferenceArrivesVerbatim() async throws {
        let tools = try FakeSecretTools()
        defer { tools.remove() }
        let reference = "op://vault/it'em/$(id)`id`"

        let output = try await PasswordSourceResolver.resolve(.onePassword(reference: reference), environment: tools.environment)

        #expect(output == "[read][--no-newline][--][\(reference)]")
    }

    @Test("A secret manager CLI missing from the search path is reported by name")
    func missingToolIsReportedByName() throws {
        let empty = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-empty-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: empty, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: empty) }

        #expect(throws: PasswordSourceResolver.ResolutionError.toolNotInstalled(name: "vault")) {
            _ = try PasswordSourceResolver.externalTool(
                for: .vault(path: "secret/data/db", field: "password"),
                environment: ["PATH": empty.path]
            )
        }
    }

    @Test("Extracts a JSON field from a secret string")
    func extractsJsonField() throws {
        let value = try PasswordSourceResolver.extractJsonField(
            "password", from: #"{"username":"admin","password":"s3cret"}"#
        )
        #expect(value == "s3cret")
    }

    @Test("Throws when the JSON key is missing")
    func throwsWhenJsonKeyMissing() {
        #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            _ = try PasswordSourceResolver.extractJsonField("password", from: #"{"username":"admin"}"#)
        }
    }

    @Test("Throws when the secret is not valid JSON")
    func throwsOnInvalidJson() {
        #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            _ = try PasswordSourceResolver.extractJsonField("password", from: "not json")
        }
    }

    @Test("Throws when the JSON value is null or a container, not a usable secret")
    func throwsOnNonStringJsonValue() {
        #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            _ = try PasswordSourceResolver.extractJsonField("password", from: #"{"password":null}"#)
        }
        #expect(throws: PasswordSourceResolver.ResolutionError.self) {
            _ = try PasswordSourceResolver.extractJsonField("password", from: #"{"password":{"nested":1}}"#)
        }
    }

    @Test("Extracts a numeric JSON value as its string form")
    func extractsNumericJsonValue() throws {
        let value = try PasswordSourceResolver.extractJsonField("secret", from: #"{"secret":5432}"#)
        #expect(value == "5432")
    }

    private func makeTempFile(contents: String) throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro_pwtest_\(UUID().uuidString).pw")
        try contents.write(to: url, atomically: true, encoding: .utf8)
        return url
    }

    private func uniqueEnvName() -> String {
        "TABLEPRO_PWTEST_\(UUID().uuidString.replacingOccurrences(of: "-", with: ""))"
    }
}

// Stand-ins for op, vault and aws that print each argument in brackets.
private struct FakeSecretTools {
    let folder: URL

    init() throws {
        folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-tools-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for name in ["op", "vault", "aws"] {
            let tool = folder.appendingPathComponent(name)
            try Data("#!/bin/sh\nprintf '[%s]' \"$@\"\n".utf8).write(to: tool)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        }
    }

    var environment: [String: String] {
        ["PATH": folder.path]
    }

    func path(of name: String) -> String {
        folder.appendingPathComponent(name).path
    }

    func remove() {
        try? FileManager.default.removeItem(at: folder)
    }
}

private final class LockedDuration: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: Duration = .zero

    var value: Duration {
        get { lock.withLock { stored } }
        set { lock.withLock { stored = newValue } }
    }
}

private final class RejectingPluginDriver: PluginDriverStub, @unchecked Sendable {
    struct Rejected: Error {}

    func connect() async throws {
        throw Rejected()
    }
}
