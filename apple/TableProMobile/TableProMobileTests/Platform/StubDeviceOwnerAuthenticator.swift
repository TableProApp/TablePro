import Foundation
@testable import TableProMobile
import TableProUIModels

@MainActor
final class StubDeviceOwnerAuthenticator: DeviceOwnerAuthenticating {
    let availability: BiometricAuthService.Availability
    let proof: DeviceOwnerProof?
    private let answer: Bool
    private(set) var requests = 0

    init(
        availability: BiometricAuthService.Availability = .faceID,
        proof: DeviceOwnerProof? = DeviceOwnerProof(biometry: .faceID, secret: .passcode),
        answer: Bool
    ) {
        self.availability = availability
        self.proof = proof
        self.answer = answer
    }

    func authenticate(reason: String) async -> Bool {
        requests += 1
        return answer
    }
}
