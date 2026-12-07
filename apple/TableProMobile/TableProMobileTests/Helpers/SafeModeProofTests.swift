@testable import TableProMobile
import TableProModels
import Testing

@MainActor
struct SafeModeProofTests {
    @Test("A level that asks for no proof passes without a prompt", arguments: [
        SafeModeLevel.off, .confirmWrites, .confirmAll, .readOnly
    ])
    func levelsWithoutProofNeverPrompt(_ level: SafeModeLevel) async {
        let auth = StubDeviceOwnerAuthenticator(answer: false)

        #expect(await SafeModeProof(authenticator: auth).check(under: level) == .passed)
        #expect(auth.requests == 0)
    }

    @Test("A proof level runs only once the device owner authenticates", arguments: [
        SafeModeLevel.confirmWritesWithProof, .confirmAllWithProof
    ])
    func proofLevelsAskTheOwner(_ level: SafeModeLevel) async {
        let allowed = StubDeviceOwnerAuthenticator(answer: true)
        let refused = StubDeviceOwnerAuthenticator(answer: false)

        #expect(await SafeModeProof(authenticator: allowed).check(under: level) == .passed)
        #expect(await SafeModeProof(authenticator: refused).check(under: level) == .refused)
        #expect(allowed.requests == 1)
        #expect(refused.requests == 1)
    }

    @Test("A device with no passcode cannot prove anything, so a proof level does not run")
    func noPasscodeIsUnavailable() async {
        let auth = StubDeviceOwnerAuthenticator(proof: nil, answer: true)
        let outcome = await SafeModeProof(authenticator: auth).check(under: .confirmAllWithProof)

        #expect(outcome == .unavailable)
        #expect(outcome.error != nil)
        #expect(auth.requests == 0)
    }

    @Test("A cancel has nothing to show; a device that cannot ask and a connection gone Read-Only do")
    func errorsToShow() {
        #expect(SafeModeProof.Outcome.passed.error == nil)
        #expect(SafeModeProof.Outcome.refused.error == nil)
        #expect(SafeModeProof.Outcome.unavailable.error != nil)
        #expect(SafeModeProof.Outcome.readOnly.error != nil)
    }

    @Test("A write whose connection turns Read-Only while the prompt is up does not run")
    func writeTurnedReadOnlyDuringProof() async {
        var level = SafeModeLevel.confirmWritesWithProof
        let auth = StubDeviceOwnerAuthenticator(answer: true)
        auth.whileAsking = { level = .readOnly }

        #expect(await SafeModeProof(authenticator: auth).checkWrite { level } == .readOnly)
        #expect(auth.requests == 1)
    }

    @Test("A write whose level holds through the prompt runs, and a cancel stays a cancel")
    func writeWithSteadyLevel() async {
        let allowed = StubDeviceOwnerAuthenticator(answer: true)
        let refused = StubDeviceOwnerAuthenticator(answer: false)

        #expect(await SafeModeProof(authenticator: allowed).checkWrite { .confirmAllWithProof } == .passed)
        #expect(await SafeModeProof(authenticator: refused).checkWrite { .confirmAllWithProof } == .refused)
    }
}
