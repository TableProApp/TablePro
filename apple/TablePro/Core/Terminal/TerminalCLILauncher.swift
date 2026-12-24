import AppKit
import Foundation
import os
import TableProFFI
import TableProPluginKit
import TableProTLSClientIdentity
import TableProUIModels

// Why a client did not open. A Safe Mode cancel is no failure: the user answered.
enum TerminalLaunchFailure: Error {
    case unsupported
    case notConnected
    case toolNotFound(names: [String])
    case refused(ErrorInfo)
    case denied(reason: String, readOnly: Bool)
    case cancelled
    case failed(String)
    // A file that may have written before it was stopped: the user runs it again themselves, never one click from the alert.
    case fileStopped(String)
    case sshShell(TerminalSSHShellFailure)
}

// Opens a connection's own client in a terminal, each check before the next costs more and every check before the
// Keychain: the route, the tool, its flavour, the target, then Safe Mode. Only then the secret, the trusted roots and
// the credential folder, and the core plans the client (core ADR 0133).
@MainActor
struct TerminalCLILauncher {
    struct Dependencies {
        var checkRoute: (TerminalCliRoute, Bool) throws -> Void
        var locate: ([String], ToolFamily) async -> ToolLocation
        var detectFlavour: (String) async -> TerminalCliFlavour
        var checkTarget: (TerminalCliTarget, TerminalCliFlavour) throws -> Void
        var authorize: (OperationRequest) async -> OperationDecision
        var safeModeLevel: @MainActor (UUID) -> SafeModeLevel
        var readSecret: (ConnectionSession) async -> String?
        var trustAnchors: () async throws -> SystemTrustAnchorFile?
        var credentialRoot: () throws -> URL
        var open: (TerminalRequest, TerminalWake, CancelToken?) async throws -> TerminalSession
        // The port the connection's tunnel manager lists, which a relay loses when it dies.
        var listedRelayPort: (DatabaseConnection) async -> Int?
        // A client started after all and then refused, so a quit waits for it to go.
        var discard: @MainActor (TerminalSession) -> Void = { TerminalSessions.shared.discard($0) }
        // The environment the client starts in: the login shell's tool variables over the app's.
        var environment: @MainActor () -> [String: String] = {
            let own = ProcessInfo.processInfo.environment
            return ShellEnvironmentService.shared.lastKnown?.applying(to: own) ?? own
        }

        static func live(gate: any ExecutionGate) -> Dependencies {
            Dependencies(
                checkRoute: { try terminalCliRoute(route: $0, relayed: $1) },
                locate: { await ShellEnvironmentService.shared.locate($0, family: $1) },
                detectFlavour: { (try? await terminalCliFlavour(toolPath: $0)) ?? .unidentified },
                checkTarget: { try terminalCliCheck(target: $0, flavour: $1) },
                authorize: { await gate.authorize($0) },
                safeModeLevel: { ExecutionGateProvider.effectiveSafeModeLevel(for: $0) },
                readSecret: { await TerminalCLILauncher.storedSecret(of: $0) },
                trustAnchors: {
                    try await Task.detached { try SystemTrustAnchors.shared.writeFile() }.value
                },
                credentialRoot: { try TerminalCredentialRoot.prepare() },
                open: { try await openTerminal(request: $0, listener: $1, cancel: $2) },
                listedRelayPort: { await DatabaseManager.shared.listedRelayPort(for: $0) }
            )
        }
    }

    struct Launch {
        let client: TerminalCLIRegistry.Client
        let session: TerminalSession
        let wake: TerminalWake
        let trustAnchors: SystemTrustAnchorFile?
        // Dials the relay the app holds for the session, which goes when its tunnel or proxy does.
        let relayed: Bool
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "Terminal")

    let dependencies: Dependencies

    // How often a running open rechecks what the app can change without a call into the core: the launch still wanted,
    // and the Safe Mode level it was approved at.
    static let openWatchInterval: Duration = .milliseconds(50)

    // `stillWanted` is asked before the Keychain and around the core's open, which takes up to the client's --version
    // probe. Each open gets a token from `cancelToken`, which the launch's withdrawal cancels at once; a change only
    // `stillWanted` or the Safe Mode level shows cancels it within `openWatchInterval`. The core checks the token right
    // before the spawn, and a change after that check leaves the started client to the caller, which closes it when the
    // result arrives (core ADR 0133).
    func launch(
        session: ConnectionSession,
        size: TerminalSize,
        appearance: NSAppearance,
        only reopened: TerminalCLIRegistry.Client? = nil,
        database shown: String? = nil,
        script: TerminalCliScript? = nil,
        cancelToken: @MainActor () -> CancelToken? = { CancelToken() },
        stillWanted: @escaping @MainActor () -> Bool = { true }
    ) async throws -> Launch {
        guard session.reportedStatus.isConnected else { throw TerminalLaunchFailure.notConnected }
        let saved = session.connection
        guard let entry = TerminalCLIRegistry.entry(for: session),
              script == nil || TerminalCLIRegistry.runsFiles(entry.engine)
        else {
            throw TerminalLaunchFailure.unsupported
        }
        var target = TerminalCLIRegistry.target(for: session, engine: entry.engine, database: shown)
        let route = TerminalCLIRegistry.route(for: saved.enabledTunnelKinds)
        let relayed = target.relayPort != nil
        try refusing { try dependencies.checkRoute(route, relayed) }
        guard TerminalCLIRegistry.relayHolds(target.relayPort, in: session),
              await relayListed(target.relayPort, for: saved)
        else {
            throw TerminalLaunchFailure.notConnected
        }

        // Only the names whose plan takes the target are looked for, as the menu offers them; a target none takes
        // is refused with the first one's reason.
        let environment = dependencies.environment()
        if target.engine == .postgres, target.tls.caFile?.isEmpty ?? true {
            target.tls.caFile = Self.libpqRootFile(environment: environment)
        }
        var candidates: [TerminalCLIRegistry.Client] = []
        var firstRefusal: Error?
        // A Reopen runs the client the tab ran, never another the PATH offers now.
        for client in entry.clients where client.name == (reopened?.name ?? client.name) {
            do {
                try refusing { try dependencies.checkTarget(target, client.flavour) }
                candidates.append(client)
            } catch {
                firstRefusal = firstRefusal ?? error
            }
        }
        guard !candidates.isEmpty else { throw firstRefusal ?? TerminalLaunchFailure.unsupported }
        let names = candidates.map(\.name)
        let location = await dependencies.locate(names, entry.family)
        guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
        guard case .found(let path, _) = location else {
            throw TerminalLaunchFailure.toolNotFound(names: names)
        }
        let client = TerminalCLIRegistry.client(named: (path as NSString).lastPathComponent) ?? candidates[0]
        if entry.family == .mySQL || entry.engine == .sqlServer {
            // A `mysql` that is MariaDB's client, or the other way round, or a `sqlcmd` on ODBC rather than Go, is
            // checked as what it prints for its version.
            let detected = await dependencies.detectFlavour(path)
            guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
            if detected != client.flavour {
                try refusing { try dependencies.checkTarget(target, detected) }
            }
        }

        let runsFile = script != nil
        var approvedLevel = try await authorize(client, runsFile: runsFile, on: saved)
        guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
        let secret = await dependencies.readSecret(session)
        guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
        let anchors = Self.needsSystemRoots(target, environment: environment) ? try await dependencies.trustAnchors() : nil
        do {
            guard await relayListed(target.relayPort, for: saved) else { throw TerminalLaunchFailure.notConnected }
            guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
            // A level changed while the Keychain or the tunnel answered decides again, so a switch to Read-Only stops
            // the client.
            approvedLevel = try await reconfirm(
                approvedLevel, client: client, runsFile: runsFile, on: saved, stillWanted: stillWanted
            )
            let root = try dependencies.credentialRoot()
            let command = TerminalCommand.cli(
                target: target,
                route: route,
                secret: secret,
                toolPath: path,
                rootsFile: anchors?.url.path,
                credentialRoot: root.path,
                script: script
            )
            let request = TerminalLaunch.request(command, size: size, appearance: appearance)
            var opened: (session: TerminalSession, wake: TerminalWake)?
            while opened == nil {
                guard stillWanted(), let attempt = cancelToken(), !attempt.isCancelled() else {
                    throw TerminalLaunchFailure.cancelled
                }
                do {
                    opened = try await open(request, approvedLevel: approvedLevel, on: saved, attempt: attempt, stillWanted: stillWanted)
                } catch OpenInterruption.startedAcrossAChange where runsFile {
                    throw TerminalLaunchFailure.fileStopped(Self.stoppedFileMessage(for: client))
                } catch is OpenInterruption {
                    approvedLevel = try await reconfirm(
                        approvedLevel, client: client, runsFile: runsFile, on: saved, stillWanted: stillWanted
                    )
                }
            }
            guard let opened else { throw TerminalLaunchFailure.cancelled }
            // A change in the moment between the core's last check and its return closes the client it started.
            do {
                guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
                _ = try await reconfirm(
                    approvedLevel, client: client, runsFile: runsFile, on: saved, stillWanted: stillWanted
                )
            } catch {
                dependencies.discard(opened.session)
                throw error
            }
            return Launch(client: client, session: opened.session, wake: opened.wake, trustAnchors: anchors, relayed: relayed)
        } catch {
            anchors?.remove()
            throw error
        }
    }

    // A relay that died while the connect still ran leaves the session live, since no recovery starts then; only its
    // tunnel manager stops listing it.
    private func relayListed(_ port: UInt16?, for connection: DatabaseConnection) async -> Bool {
        guard let port else { return true }
        return await dependencies.listedRelayPort(connection) == Int(port)
    }

    // The open's own token went because the approved level changed, so the launch decides again and opens anew.
    // A file that had started is never run again by itself: it may have written before it was stopped.
    private enum OpenInterruption: Error {
        case safeModeChanged
        case startedAcrossAChange
    }

    @MainActor
    private final class OpenWatch {
        var levelChanged = false
    }

    // One open, whose token this cancels when what only the app sees changes: `stillWanted`, such as the session's driver,
    // or the level the launch was approved at. Nothing calls into the core for either.
    private func open(
        _ request: TerminalRequest,
        approvedLevel: SafeModeLevel,
        on connection: DatabaseConnection,
        attempt: CancelToken,
        stillWanted: @escaping @MainActor () -> Bool
    ) async throws -> (session: TerminalSession, wake: TerminalWake) {
        let dependencies = dependencies
        let seen = OpenWatch()
        let watch = Task { @MainActor in
            while !Task.isCancelled {
                if attempt.isCancelled() || !stillWanted() {
                    attempt.cancel()
                    return
                }
                if dependencies.safeModeLevel(connection.id) != approvedLevel {
                    seen.levelChanged = true
                    attempt.cancel()
                    return
                }
                try? await Task.sleep(for: Self.openWatchInterval)
            }
        }
        defer { watch.cancel() }
        let wake = TerminalWake()
        let session: TerminalSession
        do {
            session = try await refusing { try await dependencies.open(request, wake, attempt) }
        } catch TerminalLaunchFailure.cancelled where seen.levelChanged {
            throw OpenInterruption.safeModeChanged
        }
        // The level changed after the core's last check: this client was approved at the old one, so it goes before
        // the launch asks again.
        if seen.levelChanged || dependencies.safeModeLevel(connection.id) != approvedLevel {
            dependencies.discard(session)
            throw OpenInterruption.startedAcrossAChange
        }
        return (session, wake)
    }

    private func reconfirm(
        _ approved: SafeModeLevel,
        client: TerminalCLIRegistry.Client,
        runsFile: Bool,
        on connection: DatabaseConnection,
        stillWanted: @MainActor () -> Bool
    ) async throws -> SafeModeLevel {
        try await gate.reconfirm(
            approved, title(client, runsFile: runsFile), note: note(client, runsFile: runsFile), on: connection,
            stillWanted: stillWanted
        )
    }

    private func authorize(
        _ client: TerminalCLIRegistry.Client,
        runsFile: Bool,
        on connection: DatabaseConnection
    ) async throws -> SafeModeLevel {
        try await gate.authorize(title(client, runsFile: runsFile), note: note(client, runsFile: runsFile), on: connection)
    }

    private func title(_ client: TerminalCLIRegistry.Client, runsFile: Bool) -> String {
        runsFile ? TerminalCLIRegistry.runFileTitle(for: client) : TerminalCLIRegistry.openTitle(for: client)
    }

    private func note(_ client: TerminalCLIRegistry.Client, runsFile: Bool) -> String? {
        runsFile ? Self.runFileNote(for: client) : nil
    }

    private var gate: TerminalSafeModeGate {
        TerminalSafeModeGate(decide: dependencies.authorize, level: dependencies.safeModeLevel)
    }

    static func stoppedFileMessage(for client: TerminalCLIRegistry.Client) -> String {
        String(
            format: String(localized: "Safe Mode changed as the file started, so %@ was stopped. What it had already run stays."),
            client.name
        )
    }

    static func runFileNote(for client: TerminalCLIRegistry.Client) -> String {
        String(
            format: String(localized: "%@ runs the whole file, without Safe Mode asking about each statement."),
            client.name
        )
    }

    // A verifying mode with no CA file of its own checks the server against the system's roots, written as PEM. psql
    // follows the driver's rule instead, so a PGSSLROOTCERT or ~/.postgresql/root.crt the session trusts stays the one.
    static func needsSystemRoots(
        _ target: TerminalCliTarget,
        environment: [String: String] = ProcessInfo.processInfo.environment,
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> Bool {
        if target.engine == .postgres {
            if environment["PGSSLROOTCERT"] == "system" {
                return target.tls.mode != .disable && target.tls.mode != .prefer && target.tls.mode != .require
                    && (target.tls.caFile?.isEmpty ?? true)
            }
            return LibPQSystemTrustRule.usesSystemTrustAnchors(
                verifiesHostname: target.tls.mode == .verifyFull,
                caCertificatePath: target.tls.caFile ?? "",
                host: target.host,
                environment: environment,
                fileExists: fileExists
            )
        }
        switch target.tls.mode {
        case .verifyCa, .verifyFull, .strict: return target.tls.caFile?.isEmpty ?? true
        case .disable, .prefer, .require: return false
        }
    }

    // The root file libpq reads when the connection names none, which the client is given as its CA file: an absolute
    // PGSSLROOTCERT that exists, else ~/.postgresql/root.crt when it is there. `system` is the system's roots.
    static func libpqRootFile(
        environment: [String: String],
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> String? {
        if let named = environment["PGSSLROOTCERT"], !named.isEmpty {
            return named.hasPrefix("/") && fileExists(named) ? named : nil
        }
        let path = LibPQSystemTrustRule.defaultRootCertificatePath(environment: environment)
        return fileExists(path) ? path : nil
    }

    // The secret the Keychain holds for the connection, else the one the session signed in with. Never
    // ConnectionCredentialResolver.resolveSignIn: a password source runs a command that may ask for Touch ID, a Vault
    // role leases a database user and IAM mints a token, none of which opening a terminal asked for. The data
    // protection Keychain read never shows UI.
    static func storedSecret(of session: ConnectionSession) async -> String? {
        let connection = session.connection
        guard !connection.usesIAMToken else { return nil }
        let storage = ConnectionStorage.shared
        var read = storage.passwordRead(for: connection.id)
        if case .profile(let profileId) = connection.credentialMode {
            guard let profile = CredentialProfileStorage.shared.profile(for: profileId),
                  profile.passwordMode == .stored
            else { return session.cachedPassword?.nilIfEmpty }
            read = CredentialProfileStorage.shared.passwordRead(for: profileId)
        }
        let stored = await DialedSecrets.$source.withValue(connection) {
            await DialedSecrets.read([read], for: session.effectiveConnection ?? connection)[read.key]
        }
        return stored?.nilIfEmpty ?? session.cachedPassword?.nilIfEmpty
    }

    private func refusing<T>(_ body: () async throws -> T) async throws -> T {
        do {
            return try await body()
        } catch let error as CoreError {
            throw Self.failure(error)
        }
    }

    private func refusing(_ body: () throws -> Void) throws {
        do {
            try body()
        } catch let error as CoreError {
            throw Self.failure(error)
        }
    }

    private static func failure(_ error: CoreError) -> TerminalLaunchFailure {
        switch error {
        case .Cancelled: return .cancelled
        case .Failed(let info):
            logger.error("A terminal client was refused: \(info.code, privacy: .public)")
            return .refused(info)
        }
    }
}

extension TerminalLaunchFailure {
    // Nil for a cancel, which shows nothing.
    func presentation(for client: TerminalCLIRegistry.Client?) -> ErrorPresentation? {
        if case .sshShell(let error) = self { return Self.presentation(ofShell: error) }
        let title = client.map(TerminalCLIRegistry.failureTitle(for:)) ?? String(localized: "Couldn't Open the Terminal")
        switch self {
        case .cancelled, .sshShell:
            return nil
        case .unsupported:
            return ErrorPresentation(
                title: title,
                message: String(localized: "TablePro opens no command-line client for this kind of database.")
            )
        case .notConnected:
            return ErrorPresentation(
                title: title,
                message: String(localized: "Connect first. The client opens on the connection's own settings."),
                actions: [.retry]
            )
        case .toolNotFound(let names):
            return ErrorPresentation(
                title: title,
                message: String(localized: "TablePro looked in your login shell's PATH and the usual install folders, and found no client."),
                recoverySuggestion: String(format: String(localized: "Install one of these, then try again: %@"), names.joined(separator: ", ")),
                actions: [.retry]
            )
        case .denied(let reason, let readOnly):
            return ErrorPresentation(
                title: title,
                message: readOnly
                    ? String(localized: "Safe Mode is set to Read-Only for this connection, and a client can write anything.")
                    : reason,
                actions: readOnly ? [.changeSafeMode] : []
            )
        case .failed(let message):
            return ErrorPresentation(title: title, message: message, actions: [.retry])
        case .fileStopped(let message):
            return ErrorPresentation(title: title, message: message)
        case .refused(let info):
            return Self.refusal(info, title: title)
        }
    }

    private static func refusal(_ info: ErrorInfo, title: String) -> ErrorPresentation {
        let details = ([info.code] + info.codes.filter { $0 != info.code }).joined(separator: "\n")
        let mode = info.terminal?.tlsMode.map(Self.modeName)
        switch info.code {
        case "cli.route_unsupported":
            return ErrorPresentation(
                title: title,
                message: String(localized: "This connection reaches its database through a transport only TablePro speaks, so a client here would not reach the same database."),
                details: details
            )
        case "cli.server_name_unsupported":
            return ErrorPresentation(
                title: title,
                message: String(localized: "Verify Identity checks the server's name, and this client cannot check it when it dials a local address or socket, as it does here."),
                recoverySuggestion: String(localized: "Change the connection's TLS mode, or connect in the query editor."),
                details: details,
                actions: [.editConnection]
            )
        case "cli.tls_mode_unsupported":
            return ErrorPresentation(
                title: title,
                message: String(format: String(localized: "The client cannot connect in this connection's TLS mode, %@."), mode ?? "?"),
                recoverySuggestion: String(localized: "Change the connection's TLS mode, or connect in the query editor."),
                details: details,
                actions: [.editConnection]
            )
        case "cli.trust_roots_missing":
            return ErrorPresentation(
                title: title,
                message: String(format: String(localized: "No trusted root certificate was found to check the server in %@ mode."), mode ?? "?"),
                recoverySuggestion: String(localized: "Choose the server's CA file in the connection's TLS settings."),
                details: details,
                actions: [.editConnection]
            )
        case "cli.no_native_port":
            return ErrorPresentation(
                title: title,
                message: String(
                    localized: "The client speaks ClickHouse's native protocol, whose port TablePro knows only for a direct connection on HTTP port 8123, 8443 or 443."
                ),
                details: details,
                actions: [.editConnection]
            )
        case "cli.client_identity_unsupported":
            return ErrorPresentation(
                title: title,
                message: String(localized: "The client cannot send this connection's client certificate."),
                details: details,
                actions: [.editConnection]
            )
        case "cli.ca_file_unsupported":
            return ErrorPresentation(
                title: title,
                message: String(localized: "The client checks certificates against the system's trusted roots and cannot use this connection's CA file."),
                details: details,
                actions: [.editConnection]
            )
        case "cli.hosts_not_relayed":
            return ErrorPresentation(
                title: title,
                message: String(localized: "The client reaches one server through the tunnel, and this connection names several hosts or a DNS seed list."),
                details: details,
                actions: [.editConnection]
            )
        case "cli.host_list_unsupported", "cli.host_unsupported", "cli.control_character", "cli.missing_field",
             "cli.not_absolute", "cli.missing_file":
            return ErrorPresentation(
                title: title,
                message: String(localized: "The client cannot take one of this connection's settings as it is."),
                recoverySuggestion: info.path.map { String(format: String(localized: "Check %@."), $0) },
                details: details,
                actions: [.editConnection]
            )
        default:
            return ErrorPresentation(
                title: title,
                message: String(localized: "The client could not be started."),
                details: details,
                actions: [.retry]
            )
        }
    }

    private static func modeName(_ mode: TlsModeTag) -> String {
        switch mode {
        case .disable: String(localized: "Disabled")
        case .prefer: String(localized: "Preferred")
        case .require: String(localized: "sslMode.required", defaultValue: "Required", comment: "An SSL or encryption mode")
        case .verifyCa: String(localized: "Verify CA")
        case .verifyFull: String(localized: "Verify Identity")
        case .strict: String(localized: "Strict")
        }
    }
}
