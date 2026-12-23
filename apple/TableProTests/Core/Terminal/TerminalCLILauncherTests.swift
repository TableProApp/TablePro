import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import TableProSSHConfig
import TableProTestSupport
import TableProUIModels
import Testing

// Every refusal comes before the Keychain: the route, the tool, the target and Safe Mode each stop the launch with no
// secret read (core ADR 0133).
@MainActor
struct TerminalCLILauncherTests {
    private final class Calls {
        var log: [String] = []
        var located: [String] = []
        var level: SafeModeLevel = .silent
        var levelAfterSecret: SafeModeLevel?
        // Answers in order; nil allows as the gate would.
        var decisions: [OperationDecision?] = []
        var environment: [String: String] = [:]
        var request: TerminalRequest?
        var asked: OperationRequest?
        var relayed: Bool?
        var cancel: CancelToken?
        var wanted = true
        var opens = 0
    }

    private enum Opened: Error {
        case reached
    }

    private func session(_ type: DatabaseType, mode: SSLMode = .disabled) -> ConnectionSession {
        var connection = TestFixtures.makeConnection(database: "shop", type: type)
        connection.host = "db.test"
        connection.username = "tp"
        connection.sslConfig = SSLConfiguration(mode: mode)
        var session = ConnectionSession(connection: connection)
        session.status = .connected
        return session
    }

    // What a connect through an SSH tunnel leaves in the session: the relay's port on loopback, the server behind it.
    private func tunnelled(_ type: DatabaseType, mode: SSLMode = .disabled) -> ConnectionSession {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.test"
        ssh.username = "tp"
        let connection = DatabaseConnection(
            name: "", host: "db.internal", port: type.defaultPort, database: "shop",
            username: "tp", type: type, sshConfig: ssh, sslConfig: SSLConfiguration(mode: mode)
        )
        var session = ConnectionSession(connection: connection)
        session.effectiveConnection = DatabaseManager.shared.tunneledConnection(from: connection, localPort: 61_000)
        session.status = .connected
        return session
    }

    private func dependencies(
        _ calls: Calls,
        route: @escaping (TerminalCliRoute, Bool) throws -> Void = { _, _ in },
        found: Bool = true,
        decision: OperationDecision? = nil,
        detected: TerminalCliFlavour = .mySql,
        listed: Int? = 61_000
    ) -> TerminalCLILauncher.Dependencies {
        TerminalCLILauncher.Dependencies(
            checkRoute: { calls.log.append("route"); calls.relayed = $1; try route($0, $1) },
            locate: { names, _ in
                calls.log.append("locate")
                calls.located = names
                return found ? .found(path: "/usr/local/bin/\(names[0])", source: .shellPath) : .notFound(searched: names)
            },
            detectFlavour: { _ in calls.log.append("flavour"); return detected },
            checkTarget: { calls.log.append("check"); try terminalCliCheck(target: $0, flavour: $1) },
            authorize: { request in
                calls.log.append("authorize")
                calls.asked = request
                if !calls.decisions.isEmpty, let next = calls.decisions.removeFirst() {
                    return next
                }
                if let decision {
                    return decision
                }
                return await AlwaysAllowGate().authorize(request)
            },
            safeModeLevel: { _ in calls.level },
            readSecret: { _ in
                calls.log.append("secret")
                if let next = calls.levelAfterSecret {
                    calls.level = next
                }
                return "s3cret"
            },
            trustAnchors: { calls.log.append("roots"); return nil },
            credentialRoot: { calls.log.append("root"); return FileManager.default.temporaryDirectory },
            open: { request, _, cancel in
                calls.log.append("open")
                calls.request = request
                calls.cancel = cancel
                throw Opened.reached
            },
            listedRelayPort: { _ in calls.log.append("relay"); return listed },
            environment: { calls.environment }
        )
    }

    private func launch(
        _ dependencies: TerminalCLILauncher.Dependencies,
        _ session: ConnectionSession,
        only: TerminalCLIRegistry.Client? = nil,
        script: TerminalCliScript? = nil,
        cancel: CancelToken? = nil,
        stillWanted: @escaping @MainActor () -> Bool = { true }
    ) async -> Error? {
        do {
            _ = try await TerminalCLILauncher(dependencies: dependencies).launch(
                session: session,
                size: TerminalLaunch.size(fitting: nil, scale: 2),
                appearance: NSApp.effectiveAppearance,
                only: only,
                script: script,
                cancelToken: { cancel ?? CancelToken() },
                stillWanted: stillWanted
            )
            return nil
        } catch {
            return error
        }
    }

    private static let script = TerminalCliScript(sql: "DELETE FROM orders;", database: nil, schema: "sales")

    @Test("A file reaches the core's command and never the arguments, and Safe Mode is asked about the file")
    func fileReachesTheCore() async {
        let calls = Calls()
        let error = await launch(dependencies(calls), session(.postgresql), script: Self.script)

        #expect(error is Opened)
        guard case .cli(_, _, _, _, _, _, let script) = calls.request?.command else {
            Issue.record("expected a client, got \(String(describing: calls.request))")
            return
        }
        #expect(script == Self.script)
        #expect(calls.log == ["route", "check", "locate", "authorize", "secret", "root", "open"])
        #expect(calls.asked?.kind == .writeQuery)
        #expect(calls.asked?.operationDescription == String(localized: "Run File in psql"))
        #expect(calls.asked?.note == TerminalCLILauncher.runFileNote(for: TerminalCLIRegistry.psql))
    }

    @Test("A client opened at its prompt runs no file and asks no file question")
    func promptHasNoFile() async {
        let calls = Calls()
        _ = await launch(dependencies(calls), session(.postgresql))

        guard case .cli(_, _, _, _, _, _, let script) = calls.request?.command else {
            Issue.record("expected a client, got \(String(describing: calls.request))")
            return
        }
        #expect(script == nil)
        #expect(calls.asked?.operationDescription == String(localized: "Open in psql"))
        #expect(calls.asked?.note == nil)
    }

    @Test("Redis runs no file, so one is refused before anything is looked for")
    func redisRunsNoFile() async {
        let calls = Calls()
        let error = await launch(dependencies(calls), session(.redis), script: Self.script)

        guard case .unsupported = error as? TerminalLaunchFailure else {
            Issue.record("expected unsupported, got \(String(describing: error))")
            return
        }
        #expect(calls.log.isEmpty)
    }

    @Test("Read-Only refuses a file before the Keychain")
    func readOnlyRefusesAFile() async {
        let calls = Calls()
        let deny = OperationDecision.denied(reason: "read-only", cause: .readOnly)
        let error = await launch(dependencies(calls, decision: deny), session(.postgresql), script: Self.script)

        guard case .denied(_, let readOnly) = error as? TerminalLaunchFailure else {
            Issue.record("expected a denial, got \(String(describing: error))")
            return
        }
        #expect(readOnly)
        #expect(!calls.log.contains("secret"))
    }

    @Test("A tunnel with no relay in the session is refused before the Keychain is read", arguments: [
        TerminalCliRoute.sshTunnel, .socks, .cloudSql, .cloudflare, .tunnelCommand, .remoteFile,
    ])
    func tunnelsComeBeforeTheKeychain(route: TerminalCliRoute) async {
        let calls = Calls()
        let error = await launch(
            dependencies(calls, route: { _, relayed in try terminalCliRoute(route: route, relayed: relayed) }),
            session(.postgresql)
        )

        guard case .refused(let info) = error as? TerminalLaunchFailure else {
            Issue.record("expected a refusal, got \(String(describing: error))")
            return
        }
        #expect(info.code == "cli.route_unsupported")
        #expect(calls.log == ["route"])
    }

    @Test("A target no client takes is refused before Safe Mode and the Keychain, naming its TLS mode")
    func checkRefusalComesBeforeTheKeychain() async {
        let calls = Calls()
        let error = await launch(dependencies(calls), session(.redis, mode: .verifyIdentity))

        guard case .refused(let info) = error as? TerminalLaunchFailure else {
            Issue.record("expected a refusal, got \(String(describing: error))")
            return
        }
        #expect(info.code == "cli.tls_mode_unsupported")
        #expect(info.terminal?.tlsMode == .verifyFull)
        #expect(calls.log == ["route", "check"])
        #expect(!calls.log.contains("secret"))
    }

    @Test("A missing client is reported with the names looked for, before the Keychain")
    func missingTool() async {
        let calls = Calls()
        let error = await launch(dependencies(calls, found: false), session(.mysql))

        guard case .toolNotFound(let names) = error as? TerminalLaunchFailure else {
            Issue.record("expected a missing tool, got \(String(describing: error))")
            return
        }
        #expect(names == ["mysql", "mariadb"])
        #expect(calls.log == ["route", "check", "check", "locate"])
    }

    @Test("Read-Only Safe Mode refuses before the Keychain, and offers to change the level")
    func readOnlyComesBeforeTheKeychain() async {
        let calls = Calls()
        let deny = OperationDecision.denied(reason: "read-only", cause: .readOnly)
        let error = await launch(dependencies(calls, decision: deny), session(.postgresql))

        guard case .denied(_, let readOnly) = error as? TerminalLaunchFailure else {
            Issue.record("expected a denial, got \(String(describing: error))")
            return
        }
        #expect(readOnly)
        #expect(calls.log == ["route", "check", "locate", "authorize"])
        let presentation = (error as? TerminalLaunchFailure)?.presentation(for: TerminalCLIRegistry.psql)
        #expect(presentation?.actions == [.changeSafeMode])
    }

    @Test("A MySQL-family client's flavour is read before the check, and the secret only after Safe Mode")
    func orderOfALaunchThatGetsThrough() async {
        let calls = Calls()
        let error = await launch(dependencies(calls), session(.mysql))

        #expect(error is Opened)
        #expect(calls.log == ["route", "check", "check", "locate", "flavour", "authorize", "secret", "root", "open"])
    }

    @Test("A name whose plan refuses the target is never looked for: MariaDB's client on Preferred")
    func refusedNamesAreNotLocated() async {
        let calls = Calls()
        _ = await launch(dependencies(calls), session(.mariadb, mode: .preferred))

        #expect(calls.located == ["mysql"])
    }

    @Test("A launch the tab, the connection or the module withdrew reads no secret and starts nothing")
    func withdrawnLaunchStops() async {
        let calls = Calls()
        let error = await launch(dependencies(calls), session(.postgresql), stillWanted: { false })

        guard case .cancelled = error as? TerminalLaunchFailure else {
            Issue.record("expected a cancel, got \(String(describing: error))")
            return
        }
        #expect(!calls.log.contains("secret"))
        #expect(!calls.log.contains("open"))
    }

    @Test("A client whose --version names no family is checked as such before Safe Mode, and refused on Required")
    func unidentifiedFlavourIsChecked() async {
        let calls = Calls()
        let error = await launch(dependencies(calls, detected: .unidentified), session(.mysql, mode: .required))

        guard case .refused = error as? TerminalLaunchFailure else {
            Issue.record("expected a refusal, got \(String(describing: error))")
            return
        }
        #expect(!calls.log.contains("authorize"))
        #expect(!calls.log.contains("secret"))
    }

    @Test("A sqlcmd on ODBC is checked as such before Safe Mode, and refused a name it cannot check through a tunnel")
    func sqlcmdFlavourIsChecked() async {
        let odbc = Calls()
        let refused = await launch(dependencies(odbc, detected: .unidentified), tunnelled(.mssql, mode: .verifyIdentity))

        guard case .refused(let info) = refused as? TerminalLaunchFailure else {
            Issue.record("expected a refusal, got \(String(describing: refused))")
            return
        }
        #expect(info.code == "cli.server_name_unsupported")
        #expect(odbc.log.contains("flavour"))
        #expect(!odbc.log.contains("authorize"))
        #expect(!odbc.log.contains("secret"))

        let go = Calls()
        let opened = await launch(dependencies(go, detected: .goSqlcmd), tunnelled(.mssql, mode: .verifyIdentity))
        #expect(opened is Opened)
        #expect(go.located == ["sqlcmd"])
    }

    @Test("Safe Mode turned stricter while the Keychain answers decides again, and its refusal stops the client")
    func safeModeChangedDuringSecretRead() async {
        let calls = Calls()
        calls.levelAfterSecret = .readOnly
        calls.decisions = [nil, .denied(reason: "Read-Only", cause: .readOnly)]
        let error = await launch(dependencies(calls), session(.postgresql))

        guard case .denied(_, readOnly: true) = error as? TerminalLaunchFailure else {
            Issue.record("expected a Read-Only refusal, got \(String(describing: error))")
            return
        }
        #expect(calls.log.filter { $0 == "authorize" }.count == 2)
        #expect(!calls.log.contains("open"))
    }

    @Test("A launch withdrawn while the Keychain answers writes no roots and opens nothing")
    func withdrawnDuringSecretRead() async {
        let calls = Calls()
        let error = await launch(
            dependencies(calls), session(.postgresql, mode: .verifyIdentity),
            stillWanted: { !calls.log.contains("secret") }
        )

        guard case .cancelled = error as? TerminalLaunchFailure else {
            Issue.record("expected a cancel, got \(String(describing: error))")
            return
        }
        #expect(!calls.log.contains("roots"))
        #expect(!calls.log.contains("open"))
    }

    @Test("psql gets the root file libpq reads, and no system roots, when the connection names no CA file")
    func psqlGetsLibpqRootFile() async throws {
        let home = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let folder = home.appendingPathComponent(".postgresql", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: home) }
        let rootFile = folder.appendingPathComponent("root.crt")
        try Data("roots".utf8).write(to: rootFile)
        let calls = Calls()
        calls.environment = ["HOME": home.path]
        _ = await launch(dependencies(calls), session(.postgresql, mode: .verifyIdentity))

        guard case .cli(let target, _, _, _, let rootsFile, _, _)? = calls.request?.command else {
            Issue.record("expected a client request, got \(String(describing: calls.request))")
            return
        }
        #expect(target.tls.caFile == rootFile.path)
        #expect(rootsFile == nil)
        #expect(!calls.log.contains("roots"))
    }

    // Stands in for the core's open while its --version probe runs: `during` changes what the app holds, then the open
    // waits for its token, as the core's checks do, and answers Cancelled once it goes.
    private func openThatWaits(_ calls: Calls, during change: @escaping @MainActor () -> Void) -> (
        TerminalRequest, TerminalWake, CancelToken?
    ) async throws -> TerminalSession {
        { _, _, token in
            calls.log.append("open")
            calls.cancel = token
            change()
            try? await waitUntil(timeout: .seconds(5)) { token?.isCancelled() == true }
            guard token?.isCancelled() == true else { throw Opened.reached }
            throw CoreError.Cancelled
        }
    }

    @Test("A launch's cancel cancels the core's open while its --version probe runs")
    func cancelReachesTheOpen() async {
        let calls = Calls()
        let cancel = CancelToken()
        var dependencies = dependencies(calls)
        dependencies.open = openThatWaits(calls) { cancel.cancel() }
        let error = await launch(dependencies, session(.mysql), cancel: cancel)

        guard case .cancelled = error as? TerminalLaunchFailure else {
            Issue.record("expected a cancel, got \(String(describing: error))")
            return
        }
        #expect(calls.cancel?.isCancelled() == true)
        #expect(calls.log.filter { $0 == "open" }.count == 1)
    }

    @Test("A withdrawal while the core's open runs cancels it before the client starts")
    func withdrawalCancelsTheOpen() async {
        let calls = Calls()
        var dependencies = dependencies(calls)
        dependencies.open = openThatWaits(calls) { calls.wanted = false }
        let error = await launch(dependencies, session(.postgresql), stillWanted: { calls.wanted })

        guard case .cancelled = error as? TerminalLaunchFailure else {
            Issue.record("expected a cancel, got \(String(describing: error))")
            return
        }
        #expect(calls.cancel?.isCancelled() == true)
    }

    @Test("Safe Mode turned Read-Only while the core's open runs cancels it and refuses, opening nothing more")
    func safeModeChangedDuringTheOpen() async {
        let calls = Calls()
        calls.decisions = [nil, .denied(reason: "Read-Only", cause: .readOnly)]
        var dependencies = dependencies(calls)
        dependencies.open = openThatWaits(calls) { calls.level = .readOnly }
        let error = await launch(dependencies, session(.postgresql))

        guard case .denied(_, readOnly: true) = error as? TerminalLaunchFailure else {
            Issue.record("expected a Read-Only refusal, got \(String(describing: error))")
            return
        }
        #expect(calls.cancel?.isCancelled() == true)
        #expect(calls.log.filter { $0 == "open" }.count == 1)
        #expect(calls.log.filter { $0 == "authorize" }.count == 2)
    }

    // A client the core started, as its open returns one whose cancel came after its last check, in `folder`.
    private func startedClient(in folder: URL) async throws -> TerminalSession {
        let root = folder.appendingPathComponent("credentials")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let database = folder.appendingPathComponent("tp.sqlite")
        _ = FileManager.default.createFile(atPath: database.path, contents: Data())
        let tls = TerminalCliTls(mode: .disable, caFile: nil, clientCert: nil, clientKey: nil, serverName: nil)
        let target = TerminalCliTarget(engine: .sqlite, host: "", port: 0, database: database.path, user: "", tls: tls, redisDatabase: nil)
        let request = TerminalLaunch.request(
            .cli(target: target, route: .direct, secret: nil, toolPath: "/usr/bin/sqlite3", rootsFile: nil, credentialRoot: root.path, script: nil),
            size: TerminalSize(cols: 80, rows: 24, cellWidthPx: 16, cellHeightPx: 32),
            appearance: NSApp.effectiveAppearance
        )
        return try await openTerminal(request: request, listener: TerminalWake(), cancel: nil)
    }

    @Test("A client the core started across a Safe Mode change is discarded before the launch asks again")
    func clientStartedAcrossALevelChangeIsDiscarded() async throws {
        let calls = Calls()
        calls.level = .alert
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-late-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let late = try await startedClient(in: folder)
        var dependencies = dependencies(calls)
        dependencies.open = { _, _, _ in
            calls.opens += 1
            guard calls.opens == 1 else { throw Opened.reached }
            calls.level = .silent
            return late
        }
        dependencies.discard = { session in
            calls.log.append("discard")
            session.close()
        }
        let error = await launch(dependencies, session(.postgresql))

        #expect(error as? Opened == .reached)
        #expect(calls.opens == 2)
        #expect(calls.log.filter { $0 == "discard" }.count == 1)
        #expect(late.isClosed())
    }

    @Test("A file started across a level change is stopped, told of and never run again by itself")
    func fileStartedAcrossALevelChangeIsNotRunAgain() async throws {
        let calls = Calls()
        calls.level = .alert
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-late-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let late = try await startedClient(in: folder)
        var dependencies = dependencies(calls)
        dependencies.open = { _, _, _ in
            calls.opens += 1
            calls.level = .silent
            return late
        }
        dependencies.discard = { $0.close() }
        let error = await launch(dependencies, session(.postgresql), script: Self.script)

        guard case .fileStopped(let message) = error as? TerminalLaunchFailure else {
            Issue.record("expected a stopped file, got \(String(describing: error))")
            return
        }
        #expect(message == TerminalCLILauncher.stoppedFileMessage(for: TerminalCLIRegistry.psql))
        #expect(TerminalLaunchFailure.fileStopped(message).presentation(for: TerminalCLIRegistry.psql)?.actions.isEmpty == true)
        #expect(calls.opens == 1)
        #expect(late.isClosed())
    }

    @Test("Safe Mode loosened while the core's open runs opens again at the new level")
    func safeModeLoosenedDuringTheOpen() async {
        let calls = Calls()
        calls.level = .alert
        var dependencies = dependencies(calls)
        let waiting = openThatWaits(calls) { calls.level = .silent }
        dependencies.open = { request, wake, token in
            calls.opens += 1
            guard calls.opens == 1 else {
                calls.log.append("open")
                throw Opened.reached
            }
            return try await waiting(request, wake, token)
        }
        let error = await launch(dependencies, session(.postgresql))

        #expect(error as? Opened == .reached)
        #expect(calls.opens == 2)
    }

    @Test("A cancel the core's open answers is no failure to show")
    func cancelledOpenShowsNothing() async {
        let calls = Calls()
        var dependencies = dependencies(calls)
        dependencies.open = { _, _, _ in throw CoreError.Cancelled }
        let error = await launch(dependencies, session(.postgresql), cancel: CancelToken())

        guard case .cancelled = error as? TerminalLaunchFailure else {
            Issue.record("expected a cancel, got \(String(describing: error))")
            return
        }
        #expect(TerminalLaunchFailure.cancelled.presentation(for: TerminalCLIRegistry.psql) == nil)
    }

    @Test("An unchanged level asks once")
    func safeModeAsksOnce() async {
        let calls = Calls()
        _ = await launch(dependencies(calls), session(.postgresql))

        #expect(calls.log.filter { $0 == "authorize" }.count == 1)
        #expect(calls.log.contains("open"))
    }

    @Test("A Reopen looks only for the client the tab ran")
    func reopenKeepsItsClient() async {
        let calls = Calls()
        _ = await launch(dependencies(calls, detected: .mariaDb), session(.mysql), only: TerminalCLIRegistry.mariadb)

        #expect(calls.located == ["mariadb"])
    }

    @Test("A tunnelled connection's client dials the session's relay on the tunnel's route, keeping the server's name")
    func tunnelledClientDialsTheRelay() async {
        let calls = Calls()
        let error = await launch(
            dependencies(calls, route: { try terminalCliRoute(route: $0, relayed: $1) }),
            tunnelled(.postgresql, mode: .verifyIdentity)
        )

        #expect(error is Opened)
        #expect(calls.relayed == true)
        guard case .cli(let target, let route, _, _, _, _, _)? = calls.request?.command else {
            Issue.record("expected a client request, got \(String(describing: calls.request))")
            return
        }
        #expect(route == .sshTunnel)
        #expect(target.host == "db.internal")
        #expect(target.port == 5432)
        #expect(target.relayPort == 61_000)
    }

    @Test("A relay a redial is rebuilding opens no client before the Keychain: its port is about to move")
    func recoveringRelayIsNotConnected() async {
        var recovering = tunnelled(.postgresql)
        recovering.recovery = ConnectionRecoveryProgress(attempt: 1, cause: "SSH tunnel disconnected.")
        var unsure = tunnelled(.postgresql)
        unsure.liveness = .recovering
        var direct = session(.postgresql)
        direct.liveness = .recovering

        for session in [recovering, unsure] {
            let calls = Calls()
            let error = await launch(dependencies(calls), session)
            guard case .notConnected = error as? TerminalLaunchFailure else {
                Issue.record("expected not connected, got \(String(describing: error))")
                continue
            }
            #expect(calls.log == ["route"])
        }
        let directError = await launch(dependencies(Calls()), direct)
        #expect(directError is Opened)
    }

    @Test("A relay its tunnel manager no longer lists opens no client, before the Keychain or once it is read")
    func unlistedRelayIsNotConnected() async {
        for listed in [nil, 61_001] {
            let calls = Calls()
            let error = await launch(dependencies(calls, listed: listed), tunnelled(.postgresql))

            guard case .notConnected = error as? TerminalLaunchFailure else {
                Issue.record("expected not connected for \(String(describing: listed)), got \(String(describing: error))")
                continue
            }
            #expect(calls.log == ["route", "relay"])
        }

        let late = Calls()
        var lost = dependencies(late)
        lost.listedRelayPort = { _ in
            late.log.append("relay")
            return late.log.contains("secret") ? nil : 61_000
        }
        let error = await launch(lost, tunnelled(.postgresql))
        guard case .notConnected = error as? TerminalLaunchFailure else {
            Issue.record("expected not connected once the relay went, got \(String(describing: error))")
            return
        }
        #expect(late.log.last == "relay")
        #expect(!late.log.contains("open"))

        let direct = Calls()
        _ = await launch(dependencies(direct, listed: nil), session(.postgresql))
        #expect(!direct.log.contains("relay"))
        #expect(direct.log.last == "open")
    }

    @Test("Safe Mode turned stricter while the tunnel manager answers decides again, and its refusal stops the client")
    func safeModeChangedDuringRelayLookup() async {
        let calls = Calls()
        calls.decisions = [nil, .denied(reason: "Read-Only", cause: .readOnly)]
        var dependencies = dependencies(calls)
        dependencies.listedRelayPort = { _ in
            calls.log.append("relay")
            if calls.log.contains("secret") {
                calls.level = .readOnly
            }
            return 61_000
        }
        let error = await launch(dependencies, tunnelled(.postgresql))

        guard case .denied(_, readOnly: true) = error as? TerminalLaunchFailure else {
            Issue.record("expected a Read-Only refusal, got \(String(describing: error))")
            return
        }
        #expect(calls.log.filter { $0 == "authorize" }.count == 2)
        #expect(!calls.log.contains("open"))
    }

    @Test("A relayed MySQL client in Verify Identity is refused, naming the name check, before the Keychain")
    func relayedVerifyIdentityIsRefused() async {
        let calls = Calls()
        let error = await launch(dependencies(calls), tunnelled(.mysql, mode: .verifyIdentity))

        guard case .refused(let info) = error as? TerminalLaunchFailure else {
            Issue.record("expected a refusal, got \(String(describing: error))")
            return
        }
        #expect(info.code == "cli.server_name_unsupported")
        #expect(!calls.log.contains("secret"))
        let presentation = (error as? TerminalLaunchFailure)?.presentation(for: TerminalCLIRegistry.mysql)
        #expect(presentation?.actions == [.editConnection])
    }

    @Test("A refusal a connection setting causes offers the connection, and one no setting changes offers only OK", arguments: [
        ("cli.client_identity_unsupported", true), ("cli.ca_file_unsupported", true), ("cli.hosts_not_relayed", true),
        ("cli.no_native_port", true), ("cli.route_unsupported", false),
    ])
    func refusalsOfferTheirSetting(code: String, isFixable: Bool) {
        let info = ErrorInfo(
            code: code, codes: [code], message: "", server: nil, path: nil, secret: nil, hostKey: nil, tlsFailure: nil,
            ai: nil, sync: nil, stepUp: nil
        )
        let presentation = TerminalLaunchFailure.refused(info).presentation(for: TerminalCLIRegistry.psql)
        #expect(presentation?.actions == (isFixable ? [.editConnection] : []))
    }

    @Test("A client or shell that failed to start offers Try Again")
    func failureOffersTryAgain() {
        #expect(TerminalLaunchFailure.failed("no pty").presentation(for: nil)?.actions == [.retry])
    }

    @Test("A Safe Mode cancel shows nothing")
    func cancelShowsNothing() {
        #expect(TerminalLaunchFailure.cancelled.presentation(for: TerminalCLIRegistry.psql) == nil)
    }
}
