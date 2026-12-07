import Foundation
@testable import TableProMobile
import TableProUIModels

@MainActor
final class StubDeviceOwnerAuthenticator: DeviceOwnerAuthenticating {
    let availability: BiometricAuthService.Availability
    let proof: DeviceOwnerProof?
    private let answer: Bool
    private(set) var requests = 0
    // Runs while the prompt would be up, where another window or a sync pull can change the connection.
    var whileAsking: (() -> Void)?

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
        whileAsking?()
        return answer
    }
}
