import AppKit
import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing
import UserNotifications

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

    @Test("A launch's opening is found by its tab and its program until the launch ends, and ends once")
    func openingsFollowTheirLaunch() {
        let sessions = TerminalSessions(events: AppEvents())
        let owner = UUID()
        let tab = UUID()
        var ends = 0
        let request = TerminalOpening.Request.client(database: "shop", script: nil)
        func begin() -> UUID? {
            sessions.beginLaunch(
                owner: owner, connectionId: UUID(), tabId: tab,
                opening: TerminalOpening(request: request, title: "Opening psql…") { ends += 1 }
            )
        }
        let landed = begin()
        #expect(sessions.opening(forTab: tab)?.title == "Opening psql…")
        #expect(sessions.openingTab(owner: owner, for: request) == tab)
        #expect(sessions.openingTab(owner: UUID(), for: request) == nil)
        #expect(sessions.openingTab(owner: owner, for: .client(database: "other", script: nil)) == nil)
        #expect(begin() == nil, "asked again while it starts")

        if let landed { sessions.finishLaunch(landed) }
        #expect(ends == 1)
        #expect(sessions.opening(forTab: tab) == nil)

        let cancelled = begin()
        sessions.cancelLaunch(tabId: tab)
        #expect(ends == 2)
        #expect(cancelled.map(sessions.isLaunchCurrent) == false)
        if let cancelled { sessions.finishLaunch(cancelled) }
        #expect(ends == 2)
    }

    @Test("A launch that brought no program takes its tab with it and goes back to the tab it was asked from")
    func openingTabClosesWithoutAProgram() throws {
        let tabManager = QueryTabManager()
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(database: "shop", type: .postgresql),
            tabManager: tabManager,
            toolbarState: ConnectionToolbarState()
        )
        defer { coordinator.teardown() }
        let asked = tabManager.addTerminalTab(title: "first")
        let last = tabManager.addTerminalTab(title: "last")
        tabManager.selectedTabId = asked

        let tab = UUID()
        let opening = coordinator.terminalOpening(.sshShell, title: "", tabId: tab)
        tabManager.addTerminalTab(id: tab, title: "psql")
        #expect(tabManager.selectedTabId == tab)
        opening.onEnd()
        #expect(tabManager.tabs.map(\.id) == [asked, last])
        #expect(tabManager.selectedTabId == asked)
    }

    @Test("A shell opened because the database is down outlives a failed connect, and ends with the connection once in a tab")
    func shellOpenedAloneOutlivesAFailedConnect() async throws {
        let registry = TerminalSessions(events: AppEvents())
        defer { registry.endAll() }
        let connection = UUID()
        let channel = FakeSSHShellChannel()
        let session = TerminalTabSession(
            tabId: UUID(), kind: .sshShell(connectionId: connection, server: "deploy@bastion"),
            core: try await channel.opened(), wake: TerminalWake()
        )
        session.standsAlone = true
        registry.register(session)
        let opening = registry.beginLaunch(connectionId: connection, tabId: UUID(), isSSHShell: true, standsAlone: true)

        registry.end(connectionId: connection)
        #expect(session.endCause == nil)
        #expect(!channel.isClosed)
        #expect(opening.map(registry.isLaunchCurrent) == true)

        session.standsAlone = false
        registry.register(session)
        #expect(!channel.isClosed, "the move to a tab keeps the shell")
        registry.end(connectionId: connection)
        #expect(session.endCause == .disconnect)
        #expect(channel.isClosed)
    }

    @Test("An ended program keeps its output on screen under the bar, whatever it was")
    func exitKeepsTheOutput() async throws {
        let session = TerminalTabSession(
            tabId: UUID(), kind: .sshShell(connectionId: UUID(), server: "deploy@bastion"),
            core: try await FakeSSHShellChannel().opened(), wake: TerminalWake()
        )
        defer { session.end() }
        let controller = TerminalTabController(session: session, onReopen: {}, onClose: {})
        defer { controller.teardown() }
        let stack = try #require(controller.view.subviews.first as? NSStackView)
        let terminal = try #require(stack.arrangedSubviews.first as? TerminalScrollView)
        #expect(stack.arrangedSubviews.count == 1)

        session.handle(.exited(exitCode: 1, exitSignal: nil))
        #expect(!terminal.isHidden)
        #expect(stack.arrangedSubviews.count == 2)
        #expect(controller.view.subviews.count == 1, "nothing covers the output")
    }

    @Test("Find Next looks for the last term again once the bar closed, and does nothing before the first search")
    func findNextWithTheBarClosed() async throws {
        let session = TerminalTabSession(
            tabId: UUID(), kind: .sshShell(connectionId: UUID(), server: "deploy@bastion"),
            core: try await FakeSSHShellChannel().opened(), wake: TerminalWake()
        )
        defer { session.end() }
        let controller = TerminalTabController(session: session, onReopen: {}, onClose: {})
        let stack = try #require(controller.view.subviews.first as? NSStackView)
        let finder = try #require(session.finder)

        finder.stepFind(older: false)
        #expect(!stack.arrangedSubviews.contains { $0 is TerminalFindBar })

        session.findTerm = "error"
        finder.stepFind(older: true)
        let bar = try #require(stack.arrangedSubviews.first as? TerminalFindBar)
        #expect(!bar.isEmpty)
        bar.close()
        #expect(!stack.arrangedSubviews.contains { $0 is TerminalFindBar })
        #expect(session.findTerm == "error")

        controller.teardown()
        #expect(session.finder == nil, "a tab off screen answers no find command")
    }

    @Test("A shell's exit code is its last command's, so only a client's or a death it did not choose reads as an error")
    func exitSeverity() {
        let client = TerminalTabSession.Kind.client(TerminalCLIRegistry.psql, connectionId: UUID(), database: "shop")
        #expect(TerminalTabController.exitSeverity(kind: .shell, code: 127, endedByItself: true) == .info)
        #expect(TerminalTabController.exitSeverity(kind: client, code: 0, endedByItself: true) == .info)
        #expect(TerminalTabController.exitSeverity(kind: client, code: 2, endedByItself: true) == .error)
        #expect(TerminalTabController.exitSeverity(kind: .shell, code: nil, endedByItself: false) == .error)
    }

    @Test("A local shell's place is its shell until it reports a folder, and a connection's program has none")
    func placeOfALocalShell() async throws {
        let shell = TerminalTabSession(
            tabId: UUID(), kind: .shell, core: try await FakeSSHShellChannel().opened(), wake: TerminalWake()
        )
        defer { shell.end() }
        #expect(shell.place == TerminalTabSession.shellName())
        let remote = TerminalTabSession(
            tabId: UUID(), kind: .sshShell(connectionId: UUID(), server: "deploy@bastion"),
            core: try await FakeSSHShellChannel().opened(), wake: TerminalWake()
        )
        defer { remote.end() }
        #expect(remote.place == nil)

        let home = NSHomeDirectory()
        #expect(TerminalTabSession.placeName(folder: home + "/Projects", shell: "fish") == "~/Projects")
        #expect(TerminalTabSession.placeName(folder: nil, shell: "fish") == "fish")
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
            .cli(target: target, route: .direct, secret: nil, toolPath: "/usr/bin/sqlite3", rootsFile: nil, credentialRoot: root.path, script: nil),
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
            .cli(target: target, route: .direct, secret: nil, toolPath: "/usr/bin/sqlite3", rootsFile: nil, credentialRoot: root.path, script: nil),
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

    // sqlite3 on an empty file waits on its terminal until closed, standing in for any client.
    static func openClient(in folder: URL) async throws -> (TerminalSession, TerminalWake) {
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
        let wake = TerminalWake()
        return (try await openTerminal(request: request, listener: wake, cancel: nil), wake)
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
            let (core, wake) = try await Self.openClient(in: folder)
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
        // The core checks an open's token right before it spawns, so a relay closing then starts no client.
        guard let opening = launch.flatMap(registry.cancelToken(for:)),
              let otherOpening = otherLaunch.flatMap(registry.cancelToken(for:))
        else {
            Issue.record("a launch was refused")
            return
        }

        registry.endRelayed(connectionId: connection)

        #expect(relayed.endCause == .relayClosed)
        #expect(direct.endCause == nil)
        #expect(elsewhere.endCause == nil)
        #expect(launch.map(registry.isLaunchCurrent) == false)
        #expect(otherLaunch.map(registry.isLaunchCurrent) == true)
        #expect(opening.isCancelled())
        #expect(!otherOpening.isCancelled())
        #expect(registry.session(forTab: relayed.tabId) === relayed)

        registry.end(connectionId: other)
        #expect(elsewhere.endCause == .disconnect)
    }

    @Test("A database that is down or a relay that closes leaves an SSH shell alone; a disconnect ends it as lost")
    func sshShellOutlivesItsDatabase() async throws {
        let events = AppEvents()
        let registry = TerminalSessions(events: events)
        defer { registry.endAll() }
        let connection = UUID()
        let channel = FakeSSHShellChannel()
        let core = try await channel.opened()
        let session = TerminalTabSession(
            tabId: UUID(), kind: .sshShell(connectionId: connection, server: "deploy@bastion"), core: core, wake: TerminalWake()
        )
        registry.register(session)
        #expect(session.title == "deploy@bastion")
        session.handle(.titleChanged(title: " Terminal "))
        #expect(session.title == "deploy@bastion: Terminal")
        session.handle(.titleChanged(title: ""))
        #expect(session.title == "deploy@bastion")
        let opening = registry.beginLaunch(connectionId: connection, isSSHShell: true)
        let client = registry.beginLaunch(connectionId: connection)

        registry.endRelayed(connectionId: connection)
        for status in [ConnectionStatus.error("down"), .disconnected] {
            let later = registry.beginLaunch(connectionId: connection)
            events.connectionStatusChanged.send(ConnectionStatusChange(connectionId: connection, status: status))
            try await waitUntil { later.map(registry.isLaunchCurrent) == false }
        }
        #expect(client.map(registry.isLaunchCurrent) == false)
        #expect(opening.map(registry.isLaunchCurrent) == true)
        #expect(session.endCause == nil)
        #expect(!channel.isClosed)

        registry.end(connectionId: connection)
        #expect(session.endCause == .disconnect)
        #expect(session.exitedTitle == String(localized: "Connection Lost"))
        #expect(opening.map(registry.isLaunchCurrent) == false)
        #expect(channel.isClosed)
    }

    @Test("An SSH shell whose session was lost says so, one that exited does not, and a Reopen can name another server")
    func sshShellNamesHowItEnded() async throws {
        let channel = FakeSSHShellChannel()
        let core = try await channel.opened()
        var lost = false
        let session = TerminalTabSession(
            tabId: UUID(),
            kind: .sshShell(connectionId: UUID(), server: "deploy@bastion"),
            core: core,
            wake: TerminalWake(),
            connectionLost: { lost }
        )
        defer { session.end() }
        session.handle(.exited(exitCode: 1, exitSignal: nil))
        #expect(session.endCause == nil)
        #expect(session.exitedTitle == String(localized: "Shell Exited"))

        lost = true
        session.handle(.exited(exitCode: nil, exitSignal: nil))
        #expect(session.endCause == .sshConnectionLost)
        #expect(session.exitedTitle == String(localized: "Connection Lost"))

        let next = FakeSSHShellChannel()
        session.replace(
            core: try await next.opened(),
            wake: TerminalWake(),
            trustAnchors: nil,
            kind: .sshShell(connectionId: UUID(), server: "deploy@other")
        )
        #expect(session.title == "deploy@other")
        #expect(session.endCause == nil)
    }

    @Test("A Reopen clears why the last program ended and takes the new one's relay")
    func reopenResetsTheEnd() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-reopen-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let (core, wake) = try await Self.openClient(in: folder)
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

        let (next, nextWake) = try await Self.openClient(in: folder)
        session.replace(core: next, wake: nextWake, trustAnchors: nil, relayed: false)

        #expect(session.endCause == nil)
        #expect(!session.relayed)
    }

    @Test("A folder check that does not answer leaves the new shell at home")
    func unansweredFolderCheckGivesUp() async {
        let release = DispatchSemaphore(value: 0)
        defer { release.signal() }
        let folder = await TerminalTabSession.answered(within: .milliseconds(20)) {
            release.wait()
            return "/Volumes/gone"
        }
        #expect(folder == nil)
        #expect(await TerminalTabSession.answered { "/tmp" } == "/tmp")
    }

    @Test("Events that arrived during the launch drain once the owner has registered the session, not while it is made")
    func firstDrainWaitsForTheOwner() async throws {
        final class Drains { var count = 0 }
        let wake = TerminalWake()
        wake.eventsPending()
        let drains = Drains()
        wake.attach { drains.count += 1 }
        #expect(drains.count == 0)
        try await waitUntil { drains.count == 1 }
    }

    @Test("A program's notification carries the tab's title, and leaves Notification Center once the tab has the keyboard")
    func notificationCarriesTheTabTitle() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-notify-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let presenter = RecordingNotificationPresenter()
        let notifier = TerminalNotifier(
            presenter: presenter,
            authorization: NotificationAuthorization(presenter: presenter),
            categories: NotificationCategoryRegistry(presenter: presenter),
            router: NotificationRouter(),
            settings: { NotificationSettings(isEnabled: true) },
            placement: { _ in TerminalNotifier.Placement(windowIsKey: false, bringForward: {}) }
        )
        let (core, wake) = try await Self.openClient(in: folder)
        let session = TerminalTabSession(
            tabId: UUID(),
            kind: .client(TerminalCLIRegistry.psql, connectionId: UUID(), database: "shop"),
            core: core,
            wake: wake,
            notifier: notifier
        )
        defer { session.end() }

        session.handle(.notification(title: "", body: "done"))

        try await waitUntil { !presenter.posted.isEmpty }
        #expect(presenter.posted.first?.content.title == session.title)
        #expect(presenter.posted.first?.content.body == "done")

        session.reportFocus(false)
        #expect(presenter.removedIdentifiers.isEmpty)
        session.reportFocus(true)
        #expect(presenter.removedIdentifiers == [TerminalNotifier.identifier(for: session.tabId)])
    }
}

extension GlobalStateSuites {
    @Suite(.recordingClipboard)
    @MainActor
    struct TerminalShellIntegrationTests {
        // sqlite3's .print turns octal escapes into the bytes a shell's integration sends.
        private func printEscaped(_ escaped: String, to core: TerminalSession) {
            _ = core.writeText(text: ".print \"\(escaped)\"\r")
        }

        @Test("A program's clipboard write lands only while its tab has the keyboard, and a new tab starts in its folder")
        func clipboardAndStartingFolder() async throws {
            let clipboard = try #require(RecordingClipboard.current)
            let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-shell-\(UUID().uuidString)")
            defer { try? FileManager.default.removeItem(at: folder) }
            let (core, wake) = try await TerminalSessionsTests.openClient(in: folder)
            let session = TerminalTabSession(tabId: UUID(), kind: .shell, core: core, wake: wake)
            defer { session.end() }
            #expect(await session.startingDirectoryForNewTab() == nil)

            printEscaped("\\033]52;c;bm8=\\007\\033]7;file://localhost\(folder.path)\\007", to: core)
            try await waitUntil { core.workingDirectory().hasSuffix(folder.path) }
            #expect(await session.startingDirectoryForNewTab() == folder.path)
            #expect(clipboard.writes.isEmpty)

            session.reportFocus(true)
            printEscaped("\\033]52;p;cHJpbWFyeQ==\\007\\033]52;c;eWVz\\007", to: core)
            try await waitUntil { !clipboard.writes.isEmpty }
            #expect(clipboard.writes == ["yes"])

            session.reportFocus(false)
            session.handle(.clipboardWrite(text: "late", primary: false))
            #expect(clipboard.writes == ["yes"])
        }

        @Test("The prompt commands need a shell that marks its prompts, and an ended program turns them off")
        func promptCommandsFollowTheMarks() async throws {
            let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-prompt-\(UUID().uuidString)")
            defer { try? FileManager.default.removeItem(at: folder) }
            let (core, wake) = try await TerminalSessionsTests.openClient(in: folder)
            let session = TerminalTabSession(tabId: UUID(), kind: .shell, core: core, wake: wake)
            defer { session.end() }
            session.selectLastCommandOutput()
            #expect(!session.hasPromptMarks)
            #expect(core.selectionText() == nil)
            #expect(session.findableSelection == nil)

            let command = "\\033]133;A\\007$ \\033]133;B\\007ls\\r\\n\\033]133;C\\007one\\r\\ntwo\\r\\n\\033]133;D;0\\007"
            printEscaped(command + "\\033]133;A\\007$ ", to: core)
            try await waitUntil {
                session.selectLastCommandOutput()
                return core.selectionText() == "one\ntwo"
            }
            #expect(session.hasPromptMarks)
            #expect(session.findableSelection == "one", "the find field holds one line")

            session.handle(.exited(exitCode: 0, exitSignal: nil))
            #expect(core.hasPromptMarks())
            #expect(!session.hasPromptMarks)
        }
    }
}
