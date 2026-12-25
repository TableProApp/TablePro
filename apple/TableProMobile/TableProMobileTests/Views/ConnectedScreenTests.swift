import Foundation
@testable import TableProMobile
import Testing

@MainActor
struct ConnectedScreenTests {
    private let failure = AppError(
        category: .network,
        title: "Connection Lost",
        message: "The server closed the connection.",
        recovery: nil,
        underlying: nil
    )

    private func screen(
        _ phase: ConnectionCoordinator.ConnectionPhase,
        isHeldByEditor: Bool = false
    ) -> ConnectedScreen {
        ConnectedScreen.resolve(phase: phase, isHeldByEditor: isHeldByEditor)
    }

    @Test("A connected session shows the navigators whether or not an editor holds them")
    func connectedShowsNavigators() {
        #expect(screen(.connected).showsNavigators)
        #expect(screen(.connected, isHeldByEditor: true).showsNavigators)
    }

    @Test("A failure with no unsaved edits shows the error")
    func failureShowsError() {
        let resolved = screen(.failed(failure))
        guard case .failed(let error) = resolved else {
            Issue.record("Expected the error screen, got \(resolved)")
            return
        }
        #expect(error.title == failure.title)
    }

    @Test("A lost session keeps the navigators and what was read, whether or not an editor holds them")
    func lostKeepsNavigators() {
        #expect(screen(.lost(failure)).showsNavigators)
        #expect(screen(.lost(failure), isHeldByEditor: true).showsNavigators)
    }

    @Test("A connection whose open has not started yet shows the connecting screen")
    func unopenedShowsProgress() {
        let resolved = ConnectedScreen.resolve(nil, isHeldByEditor: false)
        guard case .connecting = resolved else {
            Issue.record("Expected the connecting screen, got \(resolved)")
            return
        }
    }

    @Test("A cancelled connect shows the neutral not-connected screen, not an error")
    func cancelledShowsNotConnected() {
        let resolved = screen(.notConnected)
        guard case .notConnected = resolved else {
            Issue.record("Expected the not-connected screen, got \(resolved)")
            return
        }
    }

    @Test("A session that failed, or is opening again, under unsaved edits keeps the navigators and the editor on screen")
    func failureUnderEditsKeepsNavigators() {
        #expect(screen(.failed(failure), isHeldByEditor: true).showsNavigators)
        #expect(screen(.connecting, isHeldByEditor: true).showsNavigators)
        #expect(screen(.notConnected, isHeldByEditor: true).showsNavigators)
    }

    @Test("Connecting with no unsaved edits shows the connecting screen")
    func connectingShowsProgress() {
        let resolved = screen(.connecting)
        guard case .connecting = resolved else {
            Issue.record("Expected the connecting screen, got \(resolved)")
            return
        }
    }
}
