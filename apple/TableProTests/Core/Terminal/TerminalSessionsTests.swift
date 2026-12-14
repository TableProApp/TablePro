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
        let client = sessions.beginLaunch(connectionId: connection)
        let reopen = sessions.beginLaunch(connectionId: connection, tabId: tab)
        let shell = sessions.beginLaunch()
        let other = sessions.beginLaunch(connectionId: UUID())

        sessions.end(tabId: tab)
        #expect(!sessions.isLaunchCurrent(reopen))
        #expect(sessions.isLaunchCurrent(client))

        sessions.end(connectionId: connection)
        #expect(!sessions.isLaunchCurrent(client))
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

    @Test("A working-directory report reads as a path from a file URL or a bare path")
    func workingDirectory() {
        #expect(TerminalTabSession.path(fromWorkingDirectory: "file://host/Users/tp/src") == "/Users/tp/src")
        #expect(TerminalTabSession.path(fromWorkingDirectory: "/Users/tp") == "/Users/tp")
        #expect(TerminalTabSession.path(fromWorkingDirectory: "x-shell-cwd://x") == nil)
    }
}
