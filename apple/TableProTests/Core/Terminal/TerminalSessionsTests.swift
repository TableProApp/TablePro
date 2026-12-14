import AppKit
import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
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

    @Test("Withdrawing a launch cancels the token its open was given; one that finished keeps its token as it was")
    func withdrawalCancelsTheOpen() {
        let sessions = TerminalSessions(events: AppEvents())
        let owner = UUID()
        let connection = UUID()
        let tab = UUID()
        guard let windowLaunch = sessions.beginLaunch(owner: owner),
              let clientLaunch = sessions.beginLaunch(connectionId: connection),
              let reopen = sessions.beginLaunch(tabId: tab),
              let finished = sessions.beginLaunch(),
              let quitting = sessions.beginLaunch()
        else {
            Issue.record("a launch was refused")
            return
        }
        let tokens = [windowLaunch, clientLaunch, reopen, finished, quitting].compactMap(sessions.cancelToken(for:))
        guard tokens.count == 5 else {
            Issue.record("a launch has no token")
            return
        }

        sessions.withdrawLaunches(owner: owner)
        sessions.end(connectionId: connection)
        sessions.end(tabId: tab)
        sessions.finishLaunch(finished)
        #expect(tokens[0...2].allSatisfy { $0.isCancelled() })
        #expect(!tokens[3].isCancelled())
        #expect(sessions.cancelToken(for: finished) == nil)
        #expect(!tokens[4].isCancelled())

        sessions.endAll()
        #expect(tokens[4].isCancelled())
    }

    @Test("A client still opening follows its connection, whose loss cancels the open")
    func pendingClientFollowsItsConnection() async {
        let events = AppEvents()
        let sessions = TerminalSessions(events: events)
        let connection = UUID()
        guard let shell = sessions.beginLaunch() else {
            Issue.record("a launch was refused")
            return
        }
        #expect(!sessions.isFollowingConnections, "a shell has no connection")
        guard let client = sessions.beginLaunch(connectionId: connection),
              let token = sessions.cancelToken(for: client)
        else {
            Issue.record("a launch was refused")
            return
        }
        #expect(sessions.isFollowingConnections)

        events.connectionStatusChanged.send(ConnectionStatusChange(connectionId: connection, status: .error("lost")))
        try? await waitUntil { token.isCancelled() }

        #expect(token.isCancelled())
        #expect(!sessions.isLaunchCurrent(client))
        #expect(sessions.isLaunchCurrent(shell))
        #expect(!sessions.isFollowingConnections)
        sessions.finishLaunch(shell)
    }

    private final class Finished {
        var at: ContinuousClock.Instant?
    }

    @Test("A quit waits for a withdrawn open to finish, and for the client it hands to discard to go")
    func quitWaitsForWithdrawnOpens() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-quit-\(UUID().uuidString)")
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
        let sessions = TerminalSessions(events: AppEvents())
        guard let ticket = sessions.beginLaunch(), sessions.cancelToken(for: ticket) != nil else {
            Issue.record("a launch was refused")
            return
        }
        let finished = Finished()
        let quitting = Task { @MainActor in
            await sessions.endAllAndWait(limit: .seconds(10))
            finished.at = ContinuousClock.now
        }

        let late = try await openTerminal(request: request, listener: TerminalWake(), cancel: nil)
        let pid = pid_t(bitPattern: late.pid())
        try await waitUntil { !sessions.isLaunchCurrent(ticket) }
        #expect(finished.at == nil, "the quit waits while the withdrawn open runs")
        sessions.discard(late)
        let handedBack = ContinuousClock.now
        sessions.finishLaunch(ticket)
        await quitting.value

        #expect(pid > 0)
        #expect(kill(pid, 0) != 0, "the discarded client has gone when the quit returns")
        #expect((finished.at ?? handedBack) >= handedBack)
    }

    @Test("A quit waits for no launch still at its Safe Mode question, which has no core open to return")
    func quitSkipsALaunchBeforeItsOpen() async {
        let sessions = TerminalSessions(events: AppEvents())
        guard sessions.beginLaunch() != nil else {
            Issue.record("a launch was refused")
            return
        }
        let started = ContinuousClock.now

        await sessions.endAllAndWait(limit: .seconds(5))

        #expect(ContinuousClock.now - started < .seconds(2))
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
        let core = try await openTerminal(request: request, listener: wake, cancel: nil)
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
