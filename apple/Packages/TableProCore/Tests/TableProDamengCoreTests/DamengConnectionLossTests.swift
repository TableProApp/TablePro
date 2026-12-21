import TableProDamengCore
import Testing

@Suite("Dameng connection loss")
struct DamengConnectionLossTests {
    @Test("A session a Stop closed is reported lost")
    func closedSessionIsLost() {
        #expect(DamengConnectionLoss.isLost(isOpen: false, hasConnected: true, isRebuilding: false))
    }

    @Test("An open session, one being rebuilt and one never opened are not lost")
    func otherStatesAreNotLost() {
        #expect(!DamengConnectionLoss.isLost(isOpen: true, hasConnected: true, isRebuilding: false))
        #expect(!DamengConnectionLoss.isLost(isOpen: false, hasConnected: true, isRebuilding: true))
        #expect(!DamengConnectionLoss.isLost(isOpen: false, hasConnected: false, isRebuilding: false))
    }
}
