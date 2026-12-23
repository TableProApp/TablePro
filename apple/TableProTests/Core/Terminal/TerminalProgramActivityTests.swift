import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TerminalProgramActivityTests {
    private static let idle = TerminalProgramActivity.State(runsAnother: false, readsWholeLines: false)
    private static let statement = TerminalProgramActivity.State(runsAnother: false, readsWholeLines: true)
    private static let command = TerminalProgramActivity.State(runsAnother: true, readsWholeLines: true)

    private static func client(script: TerminalCliScript? = nil) -> TerminalTabSession.Kind {
        .client(TerminalCLIRegistry.psql, connectionId: UUID(), database: "shop", script: script)
    }

    @Test("A shell is at work only while a command runs in it")
    func shell() {
        #expect(!TerminalProgramActivity.isAtWork(.shell, pid: 1) { _ in Self.idle })
        #expect(!TerminalProgramActivity.isAtWork(.shell, pid: 1) { _ in Self.statement }, "a plain sh reads whole lines at its prompt")
        #expect(TerminalProgramActivity.isAtWork(.shell, pid: 1) { _ in Self.command })
    }

    @Test("A client is at work while a statement or another program runs, not at its prompt")
    func client() {
        #expect(!TerminalProgramActivity.isAtWork(Self.client(), pid: 1) { _ in Self.idle })
        #expect(TerminalProgramActivity.isAtWork(Self.client(), pid: 1) { _ in Self.statement })
        #expect(TerminalProgramActivity.isAtWork(Self.client(), pid: 1) { _ in Self.command })
    }

    @Test("A program that has ended is not at work; a server's shell always counts, since its commands can't be seen")
    func endedAndRemote() {
        #expect(!TerminalProgramActivity.isAtWork(.shell, pid: 1) { _ in nil })
        #expect(!TerminalProgramActivity.isAtWork(Self.client(), pid: 1) { _ in nil })
        #expect(TerminalProgramActivity.isAtWork(.sshShell(connectionId: UUID(), server: "me@host"), pid: 0) { _ in nil })
        #expect(TerminalProgramActivity.state(of: 0) == nil)
    }

    @Test("The kernel tells a client at its prompt from one running a statement")
    func realClient() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-activity-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let (core, _) = try await TerminalSessionsTests.openClient(in: folder)
        defer { core.close() }
        let pid = pid_t(bitPattern: core.pid())

        try await waitUntil { TerminalProgramActivity.state(of: pid) == Self.idle }

        let endless = "with recursive c(x) as (select 1 union all select x+1 from c) select count(*) from c;"
        #expect(core.writeText(text: endless + "\r"))
        try await waitUntil { TerminalProgramActivity.state(of: pid) == Self.statement }
        #expect(TerminalProgramActivity.isAtWork(Self.client(), pid: pid))
    }
}
