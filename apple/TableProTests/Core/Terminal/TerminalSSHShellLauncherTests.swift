import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import TableProTestSupport
import TableProUIModels
import Testing

// Safe Mode before anything reaches the server, again right before the shell starts and once more after its terminal
// opened (core ADR 0144).
@MainActor
struct TerminalSSHShellLauncherTests {
    @MainActor
    private final class Safe {
        var level: SafeModeLevel = .silent
        var asked: [String?] = []
        // Answers in order; the gate allows once they run out.
        var decisions: [OperationDecision] = []
        var onAsk: () async -> Void = {}
        var channels = 0
        var discarded = 0
    }

    private static let connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
    private static let readOnly = OperationDecision.denied(reason: "no", cause: .readOnly)

    private func launch(
        _ safe: Safe,
        _ channel: FakeSSHShellChannel,
        size: TerminalSize = TerminalSize(cols: 80, rows: 24, cellWidthPx: 16, cellHeightPx: 32),
        onChannel: @escaping @MainActor () -> Void = {},
        onOpen: @escaping @MainActor () -> Void = {},
        stillWanted: @escaping @MainActor () -> Bool = { true }
    ) async -> Result<TerminalSSHShellLauncher.Launch, TerminalLaunchFailure> {
        let dependencies = TerminalSSHShellLauncher.Dependencies(
            channel: { _ in
                safe.channels += 1
                onChannel()
                return channel
            },
            authorize: { request in
                safe.asked.append(request.operationDescription)
                await safe.onAsk()
                return safe.decisions.isEmpty ? await AlwaysAllowGate().authorize(request) : safe.decisions.removeFirst()
            },
            safeModeLevel: { _ in safe.level },
            open: {
                let session = try await $0.openTerminal(open: $1, listener: $2, cancel: $3)
                onOpen()
                return session
            },
            discard: {
                safe.discarded += 1
                $0.close()
            }
        )
        do {
            return .success(try await TerminalSSHShellLauncher(dependencies: dependencies).launch(
                connection: Self.connection, size: size, appearance: NSApp.effectiveAppearance, stillWanted: stillWanted
            ))
        } catch let failure as TerminalLaunchFailure {
            return .failure(failure)
        } catch {
            return .failure(.failed("\(error)"))
        }
    }

    private func shellFailure(
        _ result: Result<TerminalSSHShellLauncher.Launch, TerminalLaunchFailure>
    ) -> TerminalSSHShellFailure? {
        guard case .failure(.sshShell(let failure)) = result else { return nil }
        return failure
    }

    private func isCancelled(_ result: Result<TerminalSSHShellLauncher.Launch, TerminalLaunchFailure>) -> Bool {
        guard case .failure(.cancelled) = result else { return false }
        return true
    }

    @Test("A shell asks Safe Mode once, opens its terminal before it starts and says when its connection was lost")
    func opens() async throws {
        let safe = Safe()
        let channel = FakeSSHShellChannel()
        let launch = try await launch(safe, channel).get()
        defer { launch.session.close() }

        #expect(safe.asked == [String(localized: "Open SSH Shell")])
        #expect(channel.calls == ["terminal 80x24", "start", "relay"])
        #expect(launch.server == "deploy@bastion")
        #expect(!launch.connectionLost())
        channel.end(SSHShellEnd(code: nil, signal: nil, connectionLost: true))
        #expect(launch.connectionLost())
    }

    @Test("Read-Only and a size with no room ask nothing of the server")
    func refusedBeforeTheServer() async {
        let safe = Safe()
        safe.decisions = [Self.readOnly]
        let channel = FakeSSHShellChannel()
        #expect(shellFailure(await launch(safe, channel)) == .readOnly)
        let empty = TerminalSize(cols: 80, rows: 0, cellWidthPx: 16, cellHeightPx: 32)
        #expect(shellFailure(await launch(safe, channel, size: empty)) == .shell(.emptySize))
        #expect(safe.channels == 0)
        #expect(safe.asked.count == 1)
    }

    @Test("A level changed while the server gave the terminal is asked again, and a no starts no shell")
    func levelReadAgainBeforeTheStart() async {
        let safe = Safe()
        let channel = FakeSSHShellChannel(onTerminal: {
            await MainActor.run {
                safe.level = .readOnly
                safe.decisions = [Self.readOnly]
            }
        })
        #expect(shellFailure(await launch(safe, channel)) == .readOnly)
        #expect(safe.asked.count == 2)
        #expect(channel.calls == ["terminal 80x24"])
        #expect(channel.isClosed)
    }

    @Test("A level changed while the shell waits its turn to start is asked before it starts")
    func levelReadAgainAtItsTurn() async throws {
        let safe = Safe()
        let channel = FakeSSHShellChannel(onTurn: { await MainActor.run { safe.level = .alertFull } })
        let launch = try await launch(safe, channel).get()
        defer { launch.session.close() }
        #expect(safe.asked.count == 2)
        #expect(channel.calls == ["terminal 80x24", "held", "start", "relay"])
    }

    @Test("A launch withdrawn while Safe Mode asks about the started shell closes it before the answer")
    func withdrawnWhileAsking() async {
        let safe = Safe()
        let wanted = Wanted()
        let channel = FakeSSHShellChannel()
        let result = await launch(safe, channel, onOpen: {
            safe.level = .alertFull
            safe.onAsk = {
                wanted.value = false
                try? await waitUntil { channel.isClosed }
                #expect(channel.isClosed, "the shell must not wait for the answer")
            }
        }, stillWanted: { wanted.value })
        #expect(isCancelled(result))
        #expect(safe.discarded == 1)
    }

    @Test("A level changed once the shell started closes it before a tab shows it")
    func levelReadAgainAfterTheTerminal() async {
        let safe = Safe()
        let channel = FakeSSHShellChannel()
        let result = await launch(safe, channel, onOpen: {
            safe.level = .readOnly
            safe.decisions = [Self.readOnly]
        })
        #expect(shellFailure(result) == .readOnly)
        #expect(safe.discarded == 1)
        #expect(channel.isClosed)
    }

    @Test("A launch withdrawn while the server answers starts no shell and closes the channel")
    func withdrawn() async {
        let safe = Safe()
        let wanted = Wanted()
        let channel = FakeSSHShellChannel(onTerminal: { await MainActor.run { wanted.value = false } })
        #expect(isCancelled(await launch(safe, channel, stillWanted: { wanted.value })))
        #expect(channel.calls == ["terminal 80x24"])
        #expect(channel.isClosed)

        let unasked = FakeSSHShellChannel()
        wanted.value = true
        #expect(isCancelled(await launch(safe, unasked, onChannel: { wanted.value = false }, stillWanted: { wanted.value })))
        #expect(unasked.calls.isEmpty)
        #expect(unasked.isClosed)
    }

    @MainActor
    private final class Wanted {
        var value = true
    }

    @Test("The server's refusal reaches the user and closes the channel")
    func serverRefuses() async {
        let channel = FakeSSHShellChannel(refusing: .shellRefused)
        #expect(shellFailure(await launch(Safe(), channel)) == .shell(.shellRefused))
        #expect(channel.isClosed)
    }
}
