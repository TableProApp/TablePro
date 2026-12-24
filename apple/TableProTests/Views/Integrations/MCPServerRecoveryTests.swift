import Foundation
@testable import TablePro
import Testing

struct MCPServerRecoveryTests {
    @Test("A server that is off offers to turn on, a failed one to try again, and one starting or running nothing")
    func recoveryFollowsTheState() {
        #expect(MCPServerRecovery(state: .stopped) == .turnOn)
        #expect(MCPServerRecovery(state: .failed(.noBoundPort)) == .tryAgain)
        #expect(MCPServerRecovery(state: .starting) == nil)
        #expect(MCPServerRecovery(state: .running(port: 23_508)) == nil)
    }

    @MainActor
    @Test("The details button names what it does next")
    func detailsButtonFollowsTheState() {
        let shown = IntegrationsActivityLogPane.inspectorToggleTitle(isShown: true)
        let hidden = IntegrationsActivityLogPane.inspectorToggleTitle(isShown: false)
        #expect(shown != hidden)
    }
}
