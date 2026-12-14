import Foundation
@testable import TablePro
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

    @Test("A working-directory report reads as a path from a file URL or a bare path")
    func workingDirectory() {
        #expect(TerminalTabSession.path(fromWorkingDirectory: "file://host/Users/tp/src") == "/Users/tp/src")
        #expect(TerminalTabSession.path(fromWorkingDirectory: "/Users/tp") == "/Users/tp")
        #expect(TerminalTabSession.path(fromWorkingDirectory: "x-shell-cwd://x") == nil)
    }
}
