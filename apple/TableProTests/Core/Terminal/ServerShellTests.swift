import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct ServerShellTests {
    private static let connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)

    private func makeShell(on channel: FakeSSHShellChannel) -> ServerShell {
        ServerShell(dependencies: { _ in
            TerminalSSHShellLauncher.Dependencies(
                channel: { _ in channel },
                authorize: { await AlwaysAllowGate().authorize($0) },
                safeModeLevel: { _ in .silent }
            )
        }, isTerminalAvailable: { true })
    }

    @Test("A shell opened while the database is down says it is opening, then moves to a tab once and ends with its connection")
    func opensAndMovesToATab() async throws {
        let channel = FakeSSHShellChannel()
        let shell = makeShell(on: channel)
        var taken: TerminalTabSession?
        shell.open(on: Self.connection, in: nil, again: {}, onOpen: { taken = shell.takeForTab() })
        #expect(shell.isOpening)
        #expect(shell.isShown)
        #expect(shell.takeForTab() == nil)

        try await waitUntil { taken != nil }
        let session = try #require(taken)
        defer { TerminalSessions.shared.end(tabId: session.tabId) }
        #expect(!shell.isShown)
        #expect(!session.standsAlone)
        #expect(session.isRunning)
        #expect(!channel.isClosed)
        #expect(TerminalSessions.shared.session(forTab: session.tabId) === session)
    }

    @Test("Cancel goes back to the pane at once, and the server's late answer opens nothing")
    func cancelWhileOpening() async throws {
        let answer = AsyncGate()
        let channel = FakeSSHShellChannel(onTerminal: { await answer.wait() })
        let shell = makeShell(on: channel)
        var opened = false
        shell.open(on: Self.connection, in: nil, again: {}, onOpen: { opened = true })
        try await waitUntil { !channel.calls.isEmpty }

        shell.cancelOpening()
        #expect(!shell.isShown)
        await answer.open()
        try await waitUntil { channel.isClosed }
        #expect(!opened)
        #expect(shell.session == nil)
    }

    @Test("Closing the shell ends it on the server")
    func closeEndsTheShell() async throws {
        let channel = FakeSSHShellChannel()
        let shell = makeShell(on: channel)
        shell.open(on: Self.connection, in: nil, again: {}, onOpen: {})
        try await waitUntil { shell.session != nil }
        #expect(shell.session?.standsAlone == true)

        shell.close()
        #expect(!shell.isShown)
        #expect(channel.isClosed)
    }

    @Test("Close Shell asks while the shell runs, and a No keeps it; a shell that ended closes with no question")
    func closeAsksWhileTheShellRuns() async throws {
        let channel = FakeSSHShellChannel()
        let shell = makeShell(on: channel)
        #expect(shell.runningWork == nil)
        shell.open(on: Self.connection, in: nil, again: {}, onOpen: {})
        try await waitUntil { shell.session != nil }
        defer { shell.close() }
        let work = try #require(shell.runningWork)
        #expect(work.kind == .sshShell)
        #expect(work.connectionIds == [Self.connection.id])
        #expect(work.connectionName == Self.connection.name)

        var questions = 0
        await shell.closeByUser { _, _ in
            questions += 1
            return false
        }
        #expect(questions == 1)
        #expect(shell.session?.isRunning == true)

        channel.end(SSHShellEnd(code: 0, signal: nil, connectionLost: false))
        try await waitUntil { shell.session?.isRunning == false }
        #expect(shell.runningWork == nil)
        await shell.closeByUser { _, _ in
            questions += 1
            return false
        }
        #expect(questions == 1)
        #expect(!shell.isShown)
    }

    @Test("Yes to the question ends the shell, unless it moved to a tab meanwhile")
    func closeEndsOnlyTheShellAskedAbout() async throws {
        let channel = FakeSSHShellChannel()
        let shell = makeShell(on: channel)
        shell.open(on: Self.connection, in: nil, again: {}, onOpen: {})
        try await waitUntil { shell.session != nil }
        var taken: TerminalTabSession?
        await shell.closeByUser { _, _ in
            taken = shell.takeForTab()
            return true
        }
        #expect(!channel.isClosed)
        if let taken { TerminalSessions.shared.end(tabId: taken.tabId) }

        let next = FakeSSHShellChannel()
        let other = makeShell(on: next)
        other.open(on: Self.connection, in: nil, again: {}, onOpen: {})
        try await waitUntil { other.session != nil }
        await other.closeByUser { _, _ in true }
        #expect(next.isClosed)
        #expect(!other.isShown)
    }
}
