import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import Testing

@MainActor
struct TerminalSessionsTests {
    @Test("An empty registry follows no connection")
    func followsNothingWhileEmpty() {
        let sessions = TerminalSessions(events: AppEvents())
        #expect(sessions.isEmpty)
        #expect(!sessions.isFollowingConnections)
        sessions.end(connectionId: UUID())
        sessions.end(tabId: UUID())
        #expect(sessions.isEmpty)
    }

    @Test("A tab close, a disconnect or the module going off withdraws a launch still running")
    func launchesAreWithdrawn() {
        let sessions = TerminalSessions(events: AppEvents())
        let connection = UUID()
        let tab = UUID()
        let owner = UUID()
        guard let client = sessions.beginLaunch(owner: owner, connectionId: connection),
              let reopen = sessions.beginLaunch(connectionId: connection, tabId: tab),
              let shell = sessions.beginLaunch(),
              let other = sessions.beginLaunch(connectionId: UUID()),
              let windowShell = sessions.beginLaunch(owner: owner)
        else {
            Issue.record("a launch was refused")
            return
        }
        #expect(sessions.beginLaunch(tabId: tab) == nil, "one Reopen at a time per tab")

        sessions.withdrawLaunches(owner: owner)
        #expect(!sessions.isLaunchCurrent(windowShell))
        #expect(!sessions.isLaunchCurrent(client))
        #expect(sessions.isLaunchCurrent(reopen))

        sessions.end(tabId: tab)
        #expect(!sessions.isLaunchCurrent(reopen))
        #expect(sessions.beginLaunch(tabId: tab) != nil, "the tab's next Reopen may start")

        let connected = sessions.beginLaunch(connectionId: connection)
        sessions.end(connectionId: connection)
        #expect(connected.map(sessions.isLaunchCurrent) == false)
        #expect(sessions.isLaunchCurrent(shell))
        #expect(sessions.isLaunchCurrent(other))

        sessions.endAll()
        #expect(!sessions.isLaunchCurrent(shell))
        #expect(!sessions.isLaunchCurrent(other))
        #expect(!sessions.hasPendingLaunches)
    }

    @Test("Ending a session breaks what its callbacks hold, so a closed terminal frees its core")
    func endedSessionIsFreed() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-free-\(UUID().uuidString)")
        let root = folder.appendingPathComponent("credentials")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: folder) }
        let database = folder.appendingPathComponent("tp.sqlite")
        #expect(FileManager.default.createFile(atPath: database.path, contents: Data()))
        let tls = TerminalCliTls(mode: .disable, caFile: nil, clientCert: nil, clientKey: nil, serverName: nil)
        let target = TerminalCliTarget(engine: .sqlite, host: "", port: 0, database: database.path, user: "", tls: tls, redisDatabase: nil)
        let request = TerminalLaunch.request(
            .cli(target: target, route: .direct, secret: nil, toolPath: "/usr/bin/sqlite3", rootsFile: nil, credentialRoot: root.path),
            size: TerminalSize(cols: 80, rows: 24, cellWidthPx: 16, cellHeightPx: 32),
            appearance: NSApp.effectiveAppearance
        )
        let wake = TerminalWake()
        let core = try await openTerminal(request: request, listener: wake)
        let registry = TerminalSessions(events: AppEvents())
        weak var freed: TerminalTabSession?
        do {
            let session = TerminalTabSession(tabId: UUID(), kind: .shell, core: core, wake: wake)
            session.onTitleChange = { _ in _ = session.title }
            registry.register(session)
            freed = session
            registry.end(tabId: session.tabId)
        }
        #expect(freed == nil)
    }

    // sqlite3 on an empty file waits on its terminal until closed, standing in for any client.
    private func openClient(in folder: URL) async throws -> (TerminalSession, TerminalWake) {
        let root = folder.appendingPathComponent("credentials")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let database = folder.appendingPathComponent("tp.sqlite")
        _ = FileManager.default.createFile(atPath: database.path, contents: Data())
        let tls = TerminalCliTls(mode: .disable, caFile: nil, clientCert: nil, clientKey: nil, serverName: nil)
        let target = TerminalCliTarget(engine: .sqlite, host: "", port: 0, database: database.path, user: "", tls: tls, redisDatabase: nil)
        let request = TerminalLaunch.request(
            .cli(target: target, route: .direct, secret: nil, toolPath: "/usr/bin/sqlite3", rootsFile: nil, credentialRoot: root.path),
            size: TerminalSize(cols: 80, rows: 24, cellWidthPx: 16, cellHeightPx: 32),
            appearance: NSApp.effectiveAppearance
        )
        let wake = TerminalWake()
        return (try await openTerminal(request: request, listener: wake), wake)
    }

    @Test("A relay closing ends only the clients that dial it, and every launch on its connection, and the tabs stay")
    func relayClosingEndsItsClients() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-relay-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let registry = TerminalSessions(events: AppEvents())
        defer { registry.endAll() }
        let connection = UUID()
        let other = UUID()
        func client(_ connectionId: UUID, relayed: Bool) async throws -> TerminalTabSession {
            let (core, wake) = try await openClient(in: folder)
            let session = TerminalTabSession(
                tabId: UUID(),
                kind: .client(TerminalCLIRegistry.psql, connectionId: connectionId, database: "shop"),
                core: core,
                wake: wake,
                relayed: relayed
            )
            registry.register(session)
            return session
        }
        let relayed = try await client(connection, relayed: true)
        let direct = try await client(connection, relayed: false)
        let elsewhere = try await client(other, relayed: true)
        let launch = registry.beginLaunch(connectionId: connection)
        let otherLaunch = registry.beginLaunch(connectionId: other)

        registry.endRelayed(connectionId: connection)

        #expect(relayed.endCause == .relayClosed)
        #expect(direct.endCause == nil)
        #expect(elsewhere.endCause == nil)
        #expect(launch.map(registry.isLaunchCurrent) == false)
        #expect(otherLaunch.map(registry.isLaunchCurrent) == true)
        #expect(registry.session(forTab: relayed.tabId) === relayed)

        registry.end(connectionId: other)
        #expect(elsewhere.endCause == .disconnect)
    }

    @Test("A Reopen clears why the last program ended and takes the new one's relay")
    func reopenResetsTheEnd() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-reopen-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let (core, wake) = try await openClient(in: folder)
        let session = TerminalTabSession(
            tabId: UUID(),
            kind: .client(TerminalCLIRegistry.psql, connectionId: UUID(), database: "shop"),
            core: core,
            wake: wake,
            relayed: true
        )
        defer { session.end() }
        session.end(because: .relayClosed)
        #expect(session.endCause == .relayClosed)

        let (next, nextWake) = try await openClient(in: folder)
        session.replace(core: next, wake: nextWake, trustAnchors: nil, relayed: false)

        #expect(session.endCause == nil)
        #expect(!session.relayed)
    }

    @Test("A working-directory report reads as a path from a file URL or a bare path")
    func workingDirectory() {
        #expect(TerminalTabSession.path(fromWorkingDirectory: "file://host/Users/tp/src") == "/Users/tp/src")
        #expect(TerminalTabSession.path(fromWorkingDirectory: "/Users/tp") == "/Users/tp")
        #expect(TerminalTabSession.path(fromWorkingDirectory: "x-shell-cwd://x") == nil)
    }
}
