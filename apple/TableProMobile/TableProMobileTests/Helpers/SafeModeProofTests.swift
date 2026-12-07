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

    @Test("Only a device that cannot ask has an error to show")
    func onlyUnavailableCarriesAnError() {
        #expect(SafeModeProof.Outcome.passed.error == nil)
        #expect(SafeModeProof.Outcome.refused.error == nil)
    }
}
