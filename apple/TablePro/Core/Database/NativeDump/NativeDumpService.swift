//
//  NativeDumpService.swift
//  TablePro
//
//  Consolidated backup + restore state machine. The work itself is delegated to a
//  `NativeDumpRunner` so the state machine can be exercised in tests with a fake one,
//  and so an engine that dumps through its own statements can share every bit of the
//  progress, cancel and result handling that spawning a process already had.
//

import Combine
import Foundation
import os
import TableProConnectionLibrary
import TableProPluginKit
import TableProProcess
import TableProTLSClientIdentity
import Yams

// MARK: - Public Types

enum NativeDumpKind: Equatable, Sendable {
    case backup
    case restore
}

enum NativeDumpState: Equatable {
    case idle
    case running(database: String, fileURL: URL, bytesProcessed: Int64, totalBytes: Int64?)
    case cancelling
    case finished(database: String, fileURL: URL, bytesProcessed: Int64, skippedSettings: [String] = [])
    // A restore that fails part way through has already replayed some of the dump, and the
    // target is left in whatever state that reached. A backup writes only to its own file, which
    // is removed, so nothing of the user's is touched.
    case failed(message: String, targetMayBeModified: Bool)
    case cancelled
}

enum NativeDumpError: LocalizedError, Equatable {
    case binaryNotFound(name: String, installHint: String, searched: [String])
    case unsupportedDatabase
    case noSession
    case alreadyRunning
    case sourceUnreadable
    case engineStatementUnavailable
    case incompatibleTool(message: String)
    case unreachableServer(message: String)
    case nulInArgument
    case uncheckedThroughTunnel(tool: String, mode: SSLMode, supportedModes: [SSLMode])
    case systemTrustUnavailable(message: String)
    case clientKeyNamesEngine

    var errorDescription: String? {
        switch self {
        case .binaryNotFound(let name, let installHint, let searched):
            let missing = String(
                format: String(localized: "%1$@ was not found on this system. %2$@"),
                name,
                installHint
            )
            guard !searched.isEmpty else { return missing }
            let folders = searched
                .map { ($0 as NSString).abbreviatingWithTildeInPath }
                .formatted(.list(type: .and))
            return "\(missing) \(String(format: String(localized: "Looked for it in %@."), folders))"
        case .unsupportedDatabase:
            return String(localized: "This database type has no dump TablePro can drive.")
        case .noSession:
            return String(localized: "Connect to the database before starting this operation.")
        case .alreadyRunning:
            return String(localized: "An operation is already running.")
        case .sourceUnreadable:
            return String(localized: "The selected backup file is not readable.")
        case .engineStatementUnavailable:
            return String(localized: "TablePro could not read the database's own name from the connection.")
        case .incompatibleTool(let message), .unreachableServer(let message), .systemTrustUnavailable(let message):
            return message
        case .nulInArgument:
            return String(localized: "The database name or a sign-in value holds a NUL character, which a command line cannot carry.")
        case .clientKeyNamesEngine:
            return LibPQClientKeyRule.refusalMessage
        case .uncheckedThroughTunnel(let tool, let mode, let supportedModes):
            return String(
                format: String(
                    localized: "This connection uses SSL Mode %2$@, which %1$@ cannot check through a tunnel. Set SSL Mode to %3$@, or connect without the tunnel."
                ),
                tool,
                mode.displayLabel,
                supportedModes.map(\.displayLabel).formatted(.list(type: .or))
            )
        }
    }
}

internal enum NativeDumpExitPolicy: Equatable, Sendable {
    case zeroExitOnly
    case toleratesUnrecognizedSessionSettings

    internal func skippedSettings(exitCode: Int32, stderr: String) -> [String]? {
        switch self {
        case .zeroExitOnly:
            return nil
        case .toleratesUnrecognizedSessionSettings:
            return PostgresRestoreDiagnostics.skippedSessionSettings(exitCode: exitCode, stderr: stderr)
        }
    }
}

struct NativeDumpCommand: Equatable {
    let executable: URL
    let arguments: [String]
    let environment: [String: String]
    let stderrByteCap: Int

    // Where the tool's output goes. `pg_dump -Fc` is told a path and writes it itself, while
    // `mysqldump` and `sqlite3 .dump` write SQL to standard output for the caller to redirect.
    let delivery: NativeDumpDescriptor.OutputDelivery

    // The file standard output is redirected to, or read from on a restore. Nil when the tool
    // handles the file itself.
    let redirectedFileURL: URL?

    // A credentials file written for tools that read a password from neither the environment nor
    // standard input. Removed once the process exits, however it exits.
    let temporaryCredentialsFileURL: URL?

    let clientPluginFolder: MariaDBClientPluginFolder?

    // Which direction a redirected file goes: a restore feeds it in as standard input, a backup
    // takes standard output and writes it out.
    let isRestore: Bool

    internal let exitPolicy: NativeDumpExitPolicy

    init(
        executable: URL,
        arguments: [String],
        environment: [String: String],
        stderrByteCap: Int,
        delivery: NativeDumpDescriptor.OutputDelivery = .toolWritesFile,
        redirectedFileURL: URL? = nil,
        temporaryCredentialsFileURL: URL? = nil,
        clientPluginFolder: MariaDBClientPluginFolder? = nil,
        isRestore: Bool = false,
        exitPolicy: NativeDumpExitPolicy = .zeroExitOnly
    ) {
        self.executable = executable
        self.arguments = arguments
        self.environment = environment
        self.stderrByteCap = stderrByteCap
        self.delivery = delivery
        self.redirectedFileURL = redirectedFileURL
        self.temporaryCredentialsFileURL = temporaryCredentialsFileURL
        self.clientPluginFolder = clientPluginFolder
        self.isRestore = isRestore
        self.exitPolicy = exitPolicy
    }
}

struct NativeDumpStatementJob: Sendable, Equatable {
    let statements: [String]
    // Run after a failure and ignored. A `DETACH` inside a transaction the engine already aborted
    // fails too, and the caller has the real error to report instead of this one.
    let cleanupStatements: [String]
    let scope: DatabaseScope
    var isolatedImport: NativeDumpIsolatedImport?
    // The file or folder the user picked, or the file the isolated import builds, which an engine that keeps its SQL
    // from other files lets these statements reach.
    var hostChosenPaths: [String] = []
}

// The driver imports `archive` into `file` in an isolated engine instance before `statements` run. `directory` holds
// only that file and is removed when the run ends.
struct NativeDumpIsolatedImport: Sendable, Equatable {
    let archive: URL
    let directory: URL
    let file: URL
}

// What a run is, so the service can pick a runner without either runner accepting a shape it
// cannot execute.
enum NativeDumpJob {
    case process(NativeDumpCommand)
    case statements(NativeDumpStatementJob)
}

internal extension NativeDumpJob {
    var exitPolicy: NativeDumpExitPolicy {
        guard case .process(let command) = self else { return .zeroExitOnly }
        return command.exitPolicy
    }

    var clientPluginFolder: MariaDBClientPluginFolder? {
        guard case .process(let command) = self else { return nil }
        return command.clientPluginFolder
    }

    // For a job that never reaches a runner, which is what removes these otherwise.
    func discardTemporaryFiles() {
        let urls: [URL?]
        switch self {
        case .process(let command):
            urls = [command.temporaryCredentialsFileURL, command.clientPluginFolder?.url]
        case .statements(let job):
            urls = [job.isolatedImport?.directory]
        }
        for url in urls.compactMap(\.self) {
            try? FileManager.default.removeItem(at: url)
        }
    }
}

struct NativeDumpRunResult: Equatable {
    let exitCode: Int32
    let stderr: String
    let wasCancelled: Bool
    var targetUntouched = false
}

// Runs one backup or restore and reports how it ended. Abstracted so the state machine can be
// tested without launching a process or reaching a database.
protocol NativeDumpRunner: AnyObject {
    func start() throws
    // Safe to call more than once.
    func cancel()
    var result: NativeDumpRunResult { get async }
    // How far a restore has read its file, or nil when the runner cannot tell.
    var bytesRead: Int64? { get }
}

extension NativeDumpRunner {
    var bytesRead: Int64? { nil }
}

struct NativeDumpToolCandidate: Equatable, Sendable {
    let path: String
    let source: ToolLocation.Source
}

// Injected so a test never reads the user's login shell.
struct NativeDumpToolLookup: Sendable {
    let locate: @Sendable (_ names: [String], _ family: ToolFamily) async -> ToolLocation
    let locateAll: @Sendable (_ name: String, _ family: ToolFamily) async -> [NativeDumpToolCandidate]
    let environment: @Sendable () async -> ToolEnvironment

    static let live = NativeDumpToolLookup(
        locate: { names, family in
            await ShellEnvironmentService.shared.locate(names, family: family)
        },
        locateAll: { name, family in
            await ShellEnvironmentService.shared.locateAll([name], family: family).map {
                NativeDumpToolCandidate(path: $0.path, source: $0.source)
            }
        },
        environment: {
            await ShellEnvironmentService.shared.environment()
        }
    )
}

// MARK: - Service

@MainActor
final class NativeDumpService: ObservableObject {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "NativeDumpService")

    let kind: NativeDumpKind
    @Published private(set) var state: NativeDumpState = .idle

    private let runnerFactory: @MainActor (NativeDumpJob) -> any NativeDumpRunner
    private var runner: (any NativeDumpRunner)?
    private var byteSizeTask: Task<Void, Never>?
    private var stateObservers: [UUID: AsyncStream<NativeDumpState>.Continuation] = [:]
    private var toolName = "dump"
    private var cancelRequested = false
    private var preparation: Task<NativeDumpDescriptor.Request, any Error>?
    // The Vault lease the tool signs in with, held until the tool exits.
    private var credentialLease: VaultLeaseHold?
    private var endsCredentialLease = false
    // The roots file the tool checks the server with, removed when the tool exits.
    private var systemTrustAnchors: SystemTrustAnchorFile?
    private let runningWork: RunningWorkRegistry
    private let reportCompletion: @MainActor (OperationCompletion) -> Void
    private let toolLookup: NativeDumpToolLookup
    private var trackedRestore: TrackedRestore?

    private struct TrackedRestore {
        let workId: UUID
        let connectionId: UUID
        let connectionName: String
        let database: String
        let startedAt: ContinuousClock.Instant
    }

    func stateUpdates() -> AsyncStream<NativeDumpState> {
        let (stream, continuation) = AsyncStream<NativeDumpState>.makeStream()
        let id = UUID()
        stateObservers[id] = continuation
        continuation.yield(state)
        continuation.onTermination = { @Sendable [weak self] _ in
            Task { @MainActor in
                self?.stateObservers.removeValue(forKey: id)
            }
        }
        return stream
    }

    private func setState(_ newState: NativeDumpState) {
        state = newState
        switch newState {
        case .finished:
            releaseRunResources()
            finishTrackedRestore(.succeeded(OperationSummary()))
        case .failed(let message, _):
            releaseRunResources()
            finishTrackedRestore(.failed(reason: message))
        case .cancelled:
            releaseRunResources()
            finishTrackedRestore(.cancelled)
        case .idle, .running, .cancelling:
            break
        }
        for continuation in stateObservers.values {
            continuation.yield(newState)
        }
    }

    convenience init(kind: NativeDumpKind) {
        self.init(kind: kind, runnerFactory: { job in
            switch job {
            case .process(let command):
                return ProcessNativeDumpRunner(command: command)
            case .statements(let job):
                return InProcessDumpRunner(job: job)
            }
        })
    }

    init(
        kind: NativeDumpKind,
        runningWork: RunningWorkRegistry = .shared,
        reportCompletion: @escaping @MainActor (OperationCompletion) -> Void = {
            _ = OperationCompletionReporter.shared.report($0)
        },
        toolLookup: NativeDumpToolLookup = .live,
        runnerFactory: @escaping @MainActor (NativeDumpJob) -> any NativeDumpRunner
    ) {
        self.kind = kind
        self.runningWork = runningWork
        self.reportCompletion = reportCompletion
        self.toolLookup = toolLookup
        self.runnerFactory = runnerFactory
    }

    // A backup is tracked by its batch, which stops every database rather than the current one.
    func trackRestore(of database: String, on connection: DatabaseConnection) {
        guard kind == .restore, trackedRestore == nil else { return }
        let workId = runningWork.begin(
            .restore,
            subject: database,
            connectionName: connection.name,
            connectionIds: [connection.id]
        ) { [weak self] in
            self?.cancel()
        }
        trackedRestore = TrackedRestore(
            workId: workId,
            connectionId: connection.id,
            connectionName: connection.name,
            database: database,
            startedAt: .now
        )
    }

    private func finishTrackedRestore(_ outcome: OperationOutcome) {
        guard let tracked = trackedRestore else { return }
        trackedRestore = nil
        runningWork.end(tracked.workId)
        reportCompletion(OperationCompletion(
            kind: .restore,
            owner: .connection(tracked.connectionId),
            connectionId: tracked.connectionId,
            connectionName: tracked.connectionName,
            databaseName: tracked.database,
            elapsed: tracked.startedAt.duration(to: .now),
            outcome: outcome
        ))
    }

    // `fileURL` is the destination of a backup and the source of a restore.
    func start(
        connection: DatabaseConnection,
        database: String,
        fileURL: URL,
        scope: NativeDumpScope = .wholeDatabase,
        formatId: String? = nil,
        totalBytesEstimate: Int64? = nil
    ) async throws {
        if case .running = state { throw NativeDumpError.alreadyRunning }
        if case .cancelling = state { throw NativeDumpError.alreadyRunning }

        trackRestore(of: database, on: connection)
        do {
            try await launch(
                connection: connection,
                database: database,
                fileURL: fileURL,
                scope: scope,
                formatId: formatId,
                totalBytesEstimate: totalBytesEstimate
            )
        } catch {
            finishTrackedRestore(.failed(reason: error.localizedDescription))
            throw error
        }
    }

    private func launch(
        connection: DatabaseConnection,
        database: String,
        fileURL: URL,
        scope: NativeDumpScope,
        formatId: String?,
        totalBytesEstimate: Int64?
    ) async throws {
        guard let descriptor = NativeDumpRegistry.descriptor(for: connection.type, formatId: formatId),
              !NativeDumpRegistry.signsInWithEntra(connection)
        else {
            throw NativeDumpError.unsupportedDatabase
        }

        let session = DatabaseManager.shared.session(for: connection.id)
        guard session?.isConnected == true else { throw NativeDumpError.noSession }

        if kind == .restore, !descriptor.archiveFormat.producesDirectory {
            guard FileManager.default.isReadableFile(atPath: fileURL.path) else {
                throw NativeDumpError.sourceUnreadable
            }
        }

        var effective = session?.effectiveConnection ?? connection
        // A password on the tool's command line is readable while it runs, so that Vault user is the tool's alone and
        // is revoked when it exits.
        let exposesPassword = descriptor.exposesPasswordInArguments
        let dialed = effective
        // The connect's own resolution, errors included: a Keychain read misses every other source. Read for what the
        // session dialed, so a connection that moved since gives up no stored secret.
        let (resolvedFields, signIn, passphrase) = try await DialedSecrets.$source.withValue(session?.connection ?? connection) {
            let resolvedFields = DatabaseDriverFactory.resolvedAdditionalFields(for: dialed) ?? dialed.additionalFields
            let signIn = try await ConnectionCredentialResolver.resolveSignIn(
                for: dialed,
                fields: resolvedFields,
                override: session?.cachedPassword,
                leaseOwner: exposesPassword ? UUID() : nil
            )
            let read = ConnectionStorage.shared.sslClientKeyPassphraseRead(for: dialed.id)
            return (resolvedFields, signIn, await DialedSecrets.read([read], for: dialed)[read.key])
        }
        // A tool signs in with the Keychain secrets the driver gets beside the password.
        if let token = resolvedFields[ConnectionSecretOptions.mongoSessionTokenFieldId], !token.isEmpty {
            effective.additionalFields[ConnectionSecretOptions.mongoSessionTokenFieldId] = token
        }
        if let passphrase, !passphrase.isEmpty {
            effective.additionalFields["sslClientKeyPassphrase"] = passphrase
        }
        if let username = signIn.username {
            effective.username = username
        }
        let password = signIn.password
        releaseRunResources()
        credentialLease = signIn.lease
        endsCredentialLease = exposesPassword
        signIn.lease?.start { _ in }
        var jobStarted = false
        defer {
            if !jobStarted { releaseRunResources() }
        }
        let localFilePath = Self.localFilePath(for: effective)
        let catalog = descriptor.engineStatements == nil
            ? nil
            : await Self.resolvedCatalog(connectionId: connection.id, database: database)

        let serverVersion = session?.driver?.serverVersion
        var request = NativeDumpDescriptor.Request(
            connection: effective,
            database: database,
            fileURL: fileURL,
            password: password,
            scope: scope,
            currentCatalog: catalog,
            localFilePath: localFilePath,
            serverVersion: serverVersion
        )

        switch descriptor.mechanism {
        case .commandLineTool(let tool):
            let resolved = try await Self.resolveExecutable(
                tool: tool,
                kind: kind,
                serverVersion: serverVersion,
                fileURL: fileURL,
                lookup: toolLookup
            )
            toolName = resolved.name
            guard let prepared = try await prepare(request, with: { try await tool.prepare($0, resolved) }) else {
                return
            }
            request = prepared
            request.systemTrustAnchorsFile = try await holdSystemTrustAnchors(for: request, tool: tool)
            let toolEnvironment = await toolLookup.environment()
            let command = try Self.buildCommand(
                kind: kind,
                tool: tool,
                resolved: resolved,
                request: request,
                toolEnvironment: toolEnvironment
            )
            try run(job: .process(command), database: database, fileURL: fileURL, totalBytesEstimate: totalBytesEstimate)

        case .engineStatements(let engine):
            let scopeForRun = DatabaseManager.shared.resolvedScope(
                database: database, schema: nil, for: connection.id
            ) ?? DatabaseScope(connectionId: connection.id, database: database, schema: nil)
            let job = try Self.statementJob(
                kind: kind,
                engine: engine,
                request: request,
                alias: Self.backupAlias(),
                scope: scopeForRun
            )
            toolName = connection.type.rawValue
            try run(job: .statements(job), database: database, fileURL: fileURL, totalBytesEstimate: totalBytesEstimate)
        }

        jobStarted = true
        Self.logger.info("\(self.toolName, privacy: .public) started db=\(database, privacy: .private(mask: .hash))")
    }

    private func releaseRunResources() {
        if endsCredentialLease {
            credentialLease?.end()
        } else {
            credentialLease?.release()
        }
        credentialLease = nil
        systemTrustAnchors?.remove()
        systemTrustAnchors = nil
    }

    // Off the main actor: the first build in a minute reads every trust setting, 150 to 275 ms measured.
    private func holdSystemTrustAnchors(
        for request: NativeDumpDescriptor.Request,
        tool: NativeDumpDescriptor.CommandLineTool
    ) async throws -> URL? {
        let file = try await Task.detached { () throws -> SystemTrustAnchorFile? in
            guard tool.needsSystemTrustAnchors(request) else { return nil }
            do {
                return try SystemTrustAnchors.shared.writeFile()
            } catch {
                throw NativeDumpError.systemTrustUnavailable(message: error.localizedDescription)
            }
        }.value
        systemTrustAnchors?.remove()
        systemTrustAnchors = file
        return file?.url
    }

    // Nil when a cancel arrived while it ran: the checks it was making stop, and the run reads as cancelled rather than
    // as the error the stop caused.
    func prepare(
        _ request: NativeDumpDescriptor.Request,
        with preparation: @escaping @Sendable (NativeDumpDescriptor.Request) async throws -> NativeDumpDescriptor.Request
    ) async throws -> NativeDumpDescriptor.Request? {
        guard !cancelRequested else {
            setState(.cancelled)
            return nil
        }
        let task = Task { try await preparation(request) }
        self.preparation = task
        defer { self.preparation = nil }
        do {
            return try await task.value
        } catch {
            guard !cancelRequested else {
                setState(.cancelled)
                return nil
            }
            throw error
        }
    }

    // Where `start` ends up once the job is built; tests hand it a job for a fake runner.
    func run(
        job: NativeDumpJob,
        database: String,
        fileURL: URL,
        totalBytesEstimate: Int64? = nil
    ) throws {
        if case .running = state {
            job.discardTemporaryFiles()
            throw NativeDumpError.alreadyRunning
        }
        if case .cancelling = state {
            job.discardTemporaryFiles()
            throw NativeDumpError.alreadyRunning
        }
        guard !cancelRequested else {
            job.discardTemporaryFiles()
            setState(.cancelled)
            return
        }

        let runner = runnerFactory(job)
        try runner.start()
        self.runner = runner
        let exitPolicy = job.exitPolicy
        let pluginFolder = job.clientPluginFolder

        switch kind {
        case .backup:
            setState(.running(database: database, fileURL: fileURL, bytesProcessed: 0, totalBytes: totalBytesEstimate))
            startByteSizePolling(url: fileURL, database: database, totalBytes: totalBytesEstimate)
        case .restore:
            // Only a dump fed through standard input has an offset to read; a tool that opens the file stays indeterminate.
            let sourceSize = runner.bytesRead == nil ? nil : Self.sizeOfDestination(fileURL)
            setState(.running(database: database, fileURL: fileURL, bytesProcessed: 0, totalBytes: sourceSize))
            if let sourceSize, sourceSize > 0 {
                startInputPolling(runner: runner, url: fileURL, database: database, totalBytes: sourceSize)
            }
        }

        Task { @MainActor [weak self] in
            guard let result = await self?.runner?.result else { return }
            self?.handleTermination(
                result: result,
                database: database,
                fileURL: fileURL,
                exitPolicy: exitPolicy,
                pluginFolder: pluginFolder
            )
        }
    }

    // A cancel that arrives before the tool is running is latched rather than dropped.
    // `start` finds the binary and asks it what it is before there is anything to cancel, and both
    // steps spawn a process, so the window is real: a Cancel taken during it used to be discarded
    // and the tool launched afterwards, which on a restore means writing to the target database
    // the user just said to leave alone.
    func cancel() {
        cancelRequested = true
        preparation?.cancel()
        guard case .running = state else { return }
        setState(.cancelling)
        runner?.cancel()
    }

    // MARK: - Resolution

    nonisolated static func resolveExecutable(
        tool: NativeDumpDescriptor.CommandLineTool,
        kind: NativeDumpKind,
        serverVersion: String?,
        fileURL: URL,
        lookup: NativeDumpToolLookup
    ) async throws -> NativeDumpResolvedTool {
        switch await resolve(tool: tool, kind: kind, serverVersion: serverVersion, fileURL: fileURL, lookup: lookup) {
        case .found(let name, let path, let versionText):
            // Identifying what was found spawns the tool itself.
            return await Task.detached { tool.identify(name: name, path: path, versionText: versionText) }.value
        case .incompatible(let message):
            throw NativeDumpError.incompatibleTool(message: message)
        case .missing(let searched):
            throw NativeDumpError.binaryNotFound(
                name: tool.binaries(for: kind).formatted(.list(type: .or)),
                installHint: tool.installHint,
                searched: searched
            )
        }
    }

    enum ExecutableResolution: Equatable, Sendable {
        case found(name: String, path: String, versionText: String?)
        case incompatible(String)
        case missing(searched: [String])
    }

    // Concurrent because a pick probes each candidate's version, which spawns it.
    @concurrent
    nonisolated static func resolve(
        tool: NativeDumpDescriptor.CommandLineTool,
        kind: NativeDumpKind,
        serverVersion: String?,
        fileURL: URL,
        lookup: NativeDumpToolLookup
    ) async -> ExecutableResolution {
        let candidates = tool.binaries(for: kind)
        guard let selector = tool.selectTool else {
            switch await lookup.locate(candidates, tool.toolFamily) {
            case .found(let path, _):
                return .found(name: (path as NSString).lastPathComponent, path: path, versionText: nil)
            case .notFound(let searched):
                return .missing(searched: searched)
            case .overrideNotExecutable:
                return .missing(searched: [])
            }
        }

        var refusal: String?
        var searched: [String] = []
        for name in candidates {
            let first: NativeDumpToolCandidate
            switch await lookup.locate([name], tool.toolFamily) {
            case .found(let path, let source):
                first = NativeDumpToolCandidate(path: path, source: source)
            case .notFound(let folders):
                for folder in folders where !searched.contains(folder) {
                    searched.append(folder)
                }
                continue
            case .overrideNotExecutable:
                continue
            }
            let installed = await lookup.locateAll(name, tool.toolFamily)
            let archive = kind == .restore ? fileURL : nil
            switch selector(name, serverVersion, archive, installed.isEmpty ? [first] : installed) {
            case .found(let path, let versionText):
                return .found(name: name, path: path, versionText: versionText)
            case .incompatible(let message):
                refusal = refusal ?? message
            case .missing:
                continue
            }
        }
        return refusal.map { .incompatible($0) } ?? .missing(searched: searched)
    }

    // SQLite uses `database`; DuckDB and libSQL use a plugin-declared additional field.
    static func localFilePath(for connection: DatabaseConnection) -> String? {
        guard let field = PluginManager.shared.localFilePathField(for: connection.type) else { return nil }
        let path = connection.localFilePath(in: field)
        return path.isEmpty ? nil : path
    }

    // `COPY FROM DATABASE` names a catalog, and DuckDB derives a catalog name from the file's
    // basename: measured, `my-weird.name.db` attaches as `my-weird`, and `COPY FROM DATABASE main`
    // fails with `Catalog "main" does not exist`. DuckDB also reaches more than one catalog at once
    // through `ATTACH`, so the answer is the picked database when the engine lists it, and only
    // otherwise the one the session is on.
    static func resolvedCatalog(connectionId: UUID, database: String) async -> String? {
        guard let scope = DatabaseManager.shared.resolvedScope(
            database: database, schema: nil, for: connectionId
        ) else { return nil }
        return try? await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            let reported = (try? await driver.fetchDatabases()) ?? []
            let current = try? await driver.execute(query: "SELECT system.main.current_database()")
            return catalogName(
                picked: database,
                reported: reported,
                current: current?.rows.first?.first?.asText
            )
        }
    }

    // Pure so the choice is testable without an engine. The picked name wins when the engine says
    // it exists, because a connection with two catalogs attached has to dump the one that was
    // ticked rather than whichever the session is parked on.
    nonisolated static func catalogName(
        picked: String,
        reported: [String],
        current: String?
    ) -> String? {
        if !picked.isEmpty, reported.contains(picked) { return picked }
        if let current, !current.isEmpty { return current }
        return picked.isEmpty ? nil : picked
    }

    nonisolated static func statementJob(
        kind: NativeDumpKind,
        engine: NativeDumpDescriptor.EngineStatements,
        request: NativeDumpDescriptor.Request,
        alias: String,
        scope: DatabaseScope
    ) throws -> NativeDumpStatementJob {
        guard kind == .restore, let format = engine.isolatedImportFormat else {
            let statements = engine.statements(for: kind, request: request, alias: alias)
            guard !statements.isEmpty else { throw NativeDumpError.engineStatementUnavailable }
            return NativeDumpStatementJob(
                statements: statements,
                cleanupStatements: engine.cleanupStatements(alias),
                scope: scope,
                hostChosenPaths: [request.fileURL.path]
            )
        }
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-restore-\(UUID().uuidString)", isDirectory: true)
        var imported = request
        imported.fileURL = directory.appendingPathComponent("import").appendingPathExtension(format.fileExtension)
        let statements = engine.restoreStatements(imported, alias)
        guard !statements.isEmpty else { throw NativeDumpError.engineStatementUnavailable }
        try FileManager.default.createDirectory(
            at: directory,
            withIntermediateDirectories: false,
            attributes: [.posixPermissions: 0o700]
        )
        return NativeDumpStatementJob(
            statements: statements,
            cleanupStatements: engine.cleanupStatements(alias),
            scope: scope,
            isolatedImport: NativeDumpIsolatedImport(
                archive: request.fileURL,
                directory: directory,
                file: imported.fileURL
            ),
            hostChosenPaths: [imported.fileURL.path]
        )
    }

    // Unique per run, so a `DETACH` that could not execute leaves nothing behind that blocks the
    // next attempt with "database with name already exists".
    static func backupAlias() -> String {
        "tablepro_backup_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(12))"
    }

    // MARK: - Command Construction

    // The descriptor supplies the arguments and the environment; this adds the parts every tool
    // shares. A password never joins the argument list, because `argv` is world readable through
    // `ps`: it goes in the environment where the tool reads one, and in a `0600` file where it
    // does not.
    nonisolated static func buildCommand(
        kind: NativeDumpKind,
        tool: NativeDumpDescriptor.CommandLineTool,
        resolved: NativeDumpResolvedTool,
        request: NativeDumpDescriptor.Request,
        toolEnvironment: ToolEnvironment = ShellEnvironmentService.shared.lastKnown ?? .fallback
    ) throws -> NativeDumpCommand {
        var request = request
        let pluginFolder = try tool.clientPluginFolder(request, resolved)
        request.clientPluginFolder = pluginFolder
        var arguments: [String]
        do {
            arguments = try tool.arguments(for: kind, request: request, resolved: resolved)
        } catch {
            if let pluginFolder { try? FileManager.default.removeItem(at: pluginFolder.url) }
            throw error
        }
        var environment = toolEnvironment.applying(to: ProcessEnvironment.minimal())
        if tool.toolFamily == .dotnet {
            // A dotnet tool's launcher finds a Homebrew or per-user .NET only through DOTNET_ROOT.
            environment.merge(toolEnvironment.toolchain) { _, new in new }
        }
        environment.merge(tool.environment(request)) { _, new in new }
        if tool.requiresUntranslatedMessages {
            environment = untranslatedMessagesEnvironment(environment)
        }

        var credentialsFileURL: URL?
        let configurationEntries = tool.configurationFileEntries(request)
        if !configurationEntries.isEmpty {
            let file = try writeMongoConfigurationFile(configurationEntries)
            credentialsFileURL = file
            arguments.append("--config=\(file.path)")
        }

        let delivery = tool.delivery(for: kind)
        return NativeDumpCommand(
            executable: resolved.executableURL,
            arguments: arguments,
            environment: environment,
            stderrByteCap: 64_000,
            delivery: delivery,
            redirectedFileURL: delivery == .standardOutput ? request.fileURL : nil,
            temporaryCredentialsFileURL: credentialsFileURL,
            clientPluginFolder: pluginFolder,
            isRestore: kind == .restore,
            exitPolicy: tool.exitPolicy(for: kind)
        )
    }

    // `mongodump` and `mongorestore` read a password from neither the environment nor standard
    // input, and one in `argv` is readable by every process on the machine. Their `--config` file
    // is the remaining channel, so it is written owner-only and removed when the process exits.
    nonisolated static func writeMongoConfigurationFile(
        _ entries: [NativeDumpDescriptor.ConfigurationEntry]
    ) throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-mongo-\(UUID().uuidString).yaml")
        let contents = try mongoConfigurationText(entries)
        guard let data = contents.data(using: .utf8) else {
            throw NativeDumpError.sourceUnreadable
        }
        try data.write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        return url
    }

    // Double-quoted, so a line break or a control character in a password is escaped instead of folding into
    // another value; unlimited width, so libyaml never wraps one across lines.
    nonisolated static func mongoConfigurationText(_ entries: [NativeDumpDescriptor.ConfigurationEntry]) throws -> String {
        let pairs = entries.map { entry in
            (Node(entry.key), Node(entry.value, .implicit, .doubleQuoted))
        }
        return try Yams.serialize(node: .mapping(Node.Mapping(pairs)), width: -1, allowUnicode: true)
    }

    // The locale variables a spawned tool reads, named rather than spelled at each use site. The
    // preference-key guard scans this target's sources for a quoted string passed to a `forKey:`
    // label and reports anything outside the `com.TablePro` namespace, so a locale variable
    // written that way reads as a stray `UserDefaults` key. Comments are scanned too.
    nonisolated internal enum LocaleEnvironmentKey {
        static let everyCategory = "LC_ALL"
        static let characterHandling = "LC_CTYPE"
        static let messages = "LC_MESSAGES"
    }

    nonisolated internal static let untranslatedMessagesLocale = "C"

    nonisolated internal static func untranslatedMessagesEnvironment(_ environment: [String: String]) -> [String: String] {
        var result = environment
        let everyCategory = result.removeValue(forKey: LocaleEnvironmentKey.everyCategory)
        if let everyCategory, result[LocaleEnvironmentKey.characterHandling] == nil {
            result[LocaleEnvironmentKey.characterHandling] = everyCategory
        }
        result[LocaleEnvironmentKey.messages] = untranslatedMessagesLocale
        return result
    }

    // MARK: - Termination + Progress

    private func handleTermination(
        result: NativeDumpRunResult,
        database: String,
        fileURL: URL,
        exitPolicy: NativeDumpExitPolicy,
        pluginFolder: MariaDBClientPluginFolder?
    ) {
        byteSizeTask?.cancel()
        byteSizeTask = nil
        runner = nil

        let writtenBytes: Int64 = kind == .backup ? Self.sizeOfDestination(fileURL) : 0

        if result.wasCancelled {
            if kind == .backup { Self.removeDestination(fileURL) }
            setState(.cancelled)
            Self.logger.notice("\(self.toolName, privacy: .public) cancelled db=\(database, privacy: .private(mask: .hash))")
            return
        }

        if result.exitCode == 0 {
            setState(.finished(database: database, fileURL: fileURL, bytesProcessed: writtenBytes))
            Self.logger.info("\(self.toolName, privacy: .public) finished bytes=\(writtenBytes) db=\(database, privacy: .private(mask: .hash))")
            return
        }

        if let skipped = exitPolicy.skippedSettings(exitCode: result.exitCode, stderr: result.stderr) {
            setState(.finished(
                database: database,
                fileURL: fileURL,
                bytesProcessed: writtenBytes,
                skippedSettings: skipped
            ))
            let settings = skipped.joined(separator: ",")
            Self.logger.notice(
                """
                \(self.toolName, privacy: .public) finished skipping settings=\(settings, privacy: .public) \
                db=\(database, privacy: .private(mask: .hash))
                """
            )
            return
        }

        if kind == .backup { Self.removeDestination(fileURL) }
        let summary = pluginFolder?.refusal(in: result.stderr)
            ?? (result.stderr.isEmpty
                ? String(format: String(localized: "Process exited with code %d"), Int(result.exitCode))
                : result.stderr)
        setState(.failed(message: summary, targetMayBeModified: kind == .restore && !result.targetUntouched))
        Self.logger.error("\(self.toolName, privacy: .public) failed code=\(result.exitCode) db=\(database, privacy: .private(mask: .hash)) stderr=\(result.stderr)")
    }

    // A DuckDB Parquet backup is a folder, so its size is the sum of what is inside it and its
    // removal is recursive. `removeItem` already handles a directory; `attributesOfItem` does not
    // sum one.
    nonisolated static func sizeOfDestination(_ url: URL) -> Int64 {
        let manager = FileManager.default
        var isDirectory: ObjCBool = false
        guard manager.fileExists(atPath: url.path, isDirectory: &isDirectory) else { return 0 }
        guard isDirectory.boolValue else {
            return (try? manager.attributesOfItem(atPath: url.path)[.size] as? Int64) ?? 0
        }
        guard let enumerator = manager.enumerator(at: url, includingPropertiesForKeys: [.fileSizeKey]) else {
            return 0
        }
        var total: Int64 = 0
        for case let child as URL in enumerator {
            let size = (try? child.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
            total += Int64(size)
        }
        return total
    }

    nonisolated static func removeDestination(_ url: URL) {
        try? FileManager.default.removeItem(at: url)
    }

    private func startInputPolling(runner: any NativeDumpRunner, url: URL, database: String, totalBytes: Int64) {
        byteSizeTask?.cancel()
        byteSizeTask = Task { @MainActor [weak self, weak runner] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(250))
                guard let self, let runner, case .running = self.state, let read = runner.bytesRead else { return }
                self.setState(.running(
                    database: database,
                    fileURL: url,
                    bytesProcessed: min(read, totalBytes),
                    totalBytes: totalBytes
                ))
            }
        }
    }

    private func startByteSizePolling(url: URL, database: String, totalBytes: Int64?) {
        byteSizeTask?.cancel()
        byteSizeTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 250_000_000)
                guard let self else { return }
                guard case .running = self.state else { return }
                self.setState(.running(
                    database: database,
                    fileURL: url,
                    bytesProcessed: Self.sizeOfDestination(url),
                    totalBytes: totalBytes
                ))
            }
        }
    }
}

// MARK: - Database Size Helper

extension NativeDumpService {
    // Best-effort estimate of the database's on-disk size. Used as an upper bound for the backup
    // progress bar; the dump file is typically much smaller because of compression, so the bar
    // tops out at the size and then jumps when the tool exits.
    // Routed through `withMetadataDriver` rather than taken straight off `driver(for:)`. On the
    // session driver this query queues behind whatever the user is running and joins whatever
    // transaction a query tab left open, which is the hazard `metadataRoute` exists to avoid.
    static func estimatedDatabaseSize(
        connection: DatabaseConnection,
        database: String
    ) async -> Int64? {
        guard let query = sizeQuery(for: connection.type) else { return nil }
        guard let scope = DatabaseManager.shared.resolvedScope(
            database: database, schema: nil, for: connection.id
        ) else { return nil }
        let result = try? await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await driver.executeParameterized(query: query, parameters: [database])
        }
        guard let text = result?.rows.first?.first?.asText else { return nil }
        return Int64(text)
    }

    // An engine with no cheap size answer returns nil, which leaves the progress bar
    // indeterminate rather than showing a percentage of a number nobody measured.
    nonisolated static func sizeQuery(for type: DatabaseType) -> String? {
        switch type {
        case .postgresql, .redshift:
            return "SELECT pg_catalog.pg_database_size($1::pg_catalog.name)"
        case .mysql, .mariadb:
            return """
                SELECT COALESCE(SUM(data_length + index_length), 0)
                FROM information_schema.TABLES WHERE table_schema = ?
                """
        default:
            return nil
        }
    }
}
