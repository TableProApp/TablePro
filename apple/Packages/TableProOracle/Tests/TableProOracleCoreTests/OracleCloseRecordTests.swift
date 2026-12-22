import Foundation
@testable import TableProOracleCore
import Testing

/// Two closers reach one channel: whoever decided to close it, and the statement that was on the
/// wire when it went. The second arrives as `clientClosedConnection` and knows nothing about the
/// first, so it must not be able to talk the connection into redialing after the app let it go.
struct OracleCloseRecordTests {
    @Test func testAFreshRecordPermitsBothRecoveries() {
        var record = OracleCloseRecord()
        #expect(record.allowsReconnect)
        #expect(!record.allowsSessionSetupReplay)

        record.record(.pingTimedOut)
        #expect(record.allowsReconnect)
        #expect(record.allowsSessionSetupReplay)
    }

    @Test func testTheDyingStatementCannotOverwriteADeliberateTeardown() {
        var record = OracleCloseRecord()
        record.record(.userRequested)
        record.record(.channelAlreadyClosed)

        #expect(record.reason == .userRequested)
        #expect(!record.allowsSessionSetupReplay)
        #expect(!record.allowsReconnect)
    }

    @Test func testATeardownArrivingSecondStillFinishesTheConnection() {
        var record = OracleCloseRecord()
        record.record(.transportError)
        record.record(.userRequested)

        #expect(record.reason == .transportError)
        #expect(!record.allowsSessionSetupReplay)
        #expect(!record.allowsReconnect)
    }

    @Test func testADyingProbeCannotOverwriteAConnectDeadlineTeardown() {
        var record = OracleCloseRecord()
        record.record(.connectTimedOut)
        record.record(.channelAlreadyClosed)

        #expect(record.reason == .connectTimedOut)
        #expect(!record.allowsSessionSetupReplay)
        #expect(!record.allowsReconnect)
    }

    @Test func testCancellingAQueryDoesNotFinishTheConnection() {
        var record = OracleCloseRecord()
        record.record(.queryCancelled)

        #expect(record.allowsReconnect)
        #expect(!record.allowsSessionSetupReplay)
    }

    // A password change whose reply never came: the app has to hear the session is gone, or it reads the change as done.
    @Test(arguments: [
        OracleDisconnectReason.transportError, .channelAlreadyClosed, .fatalProtocolError,
        .queryTimedOut, .pingTimedOut, .wedgedStatement
    ])
    func testAChannelTakenFromALiveSessionReadsAsLost(_ reason: OracleDisconnectReason) {
        var record = OracleCloseRecord()
        record.record(reason)

        #expect(record.reportsLostSession(hasConnected: true, isConnected: false, sessionHeld: false))
    }

    @Test func testAReconnectEndsTheLoss() {
        var record = OracleCloseRecord()
        record.record(.transportError)
        record.clearOnConnect()

        #expect(!record.reportsLostSession(hasConnected: true, isConnected: true, sessionHeld: false))
        #expect(!record.reportsLostSession(hasConnected: true, isConnected: false, sessionHeld: false))
    }

    @Test(arguments: [
        OracleDisconnectReason.userRequested, .queryCancelled, .connectTimedOut, .connectCancelled, .abandonedLoginAttempt
    ])
    func testACloseTheAppAskedForIsNoLoss(_ reason: OracleDisconnectReason) {
        var record = OracleCloseRecord()
        record.record(reason)

        #expect(!record.reportsLostSession(hasConnected: true, isConnected: false, sessionHeld: false))
    }

    // A Stop closes the channel; the session it ends had set up what the next statement expects to find.
    @Test(arguments: [OracleDisconnectReason.queryCancelled, .abandonedLoginAttempt])
    func testAStopOnASessionHoldingStateIsALoss(_ reason: OracleDisconnectReason) {
        var record = OracleCloseRecord()
        record.record(reason)

        #expect(record.reportsLostSession(hasConnected: true, isConnected: false, sessionHeld: true))
    }

    @Test(arguments: [OracleDisconnectReason.userRequested, .connectTimedOut, .connectCancelled])
    func testATeardownIsNoLossWhateverTheSessionHeld(_ reason: OracleDisconnectReason) {
        var record = OracleCloseRecord()
        record.record(reason)

        #expect(!record.reportsLostSession(hasConnected: true, isConnected: false, sessionHeld: true))
    }

    @Test func testATeardownAfterTheDropIsNoLoss() {
        var record = OracleCloseRecord()
        record.record(.transportError)
        record.record(.userRequested)

        #expect(!record.reportsLostSession(hasConnected: true, isConnected: false, sessionHeld: false))
    }

    @Test func testNoLossBeforeTheFirstSessionOrWhileConnected() {
        var record = OracleCloseRecord()
        record.record(.transportError)

        #expect(!record.reportsLostSession(hasConnected: false, isConnected: false, sessionHeld: false))
        #expect(!record.reportsLostSession(hasConnected: true, isConnected: true, sessionHeld: false))
        #expect(!OracleCloseRecord().reportsLostSession(hasConnected: true, isConnected: false, sessionHeld: false))
    }

    /// A connect clears the reason so the next failure reads its own, and leaves `isFinished`
    /// alone: the plugin never reuses a connection the app disconnected.
    @Test func testConnectingClearsTheReasonButNotTheTeardown() {
        var record = OracleCloseRecord()
        record.record(.transportError)
        record.clearOnConnect()
        #expect(record.reason == nil)
        #expect(record.allowsReconnect)
        #expect(!record.allowsSessionSetupReplay)

        record.record(.userRequested)
        record.clearOnConnect()
        #expect(!record.allowsReconnect)
    }
}
