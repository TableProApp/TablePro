import Foundation
import LocalAuthentication
import os
import TableProUIModels

internal extension DeviceOwnerProof {
    // What `BiometricOperationAuthenticating` asks for on this Mac: Touch ID only while it is set up and not locked
    // out, and the login password always.
    static var current: DeviceOwnerProof {
        let context = LAContext()
        var error: NSError?
        let offersTouchID = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
            && context.biometryType == .touchID
        return DeviceOwnerProof(biometry: offersTouchID ? .touchID : nil, secret: .password)
    }

    // Labels read this on every toolbar update and menu open, and each LAContext asks the system, so an answer
    // serves a minute; Touch ID set up or locked out in System Settings shows in the labels after that.
    static var recent: DeviceOwnerProof {
        recentAnswer.withLock { answer in
            if let answer, answer.at.timeIntervalSinceNow > -60 { return answer.proof }
            let proof = current
            answer = (proof, Date())
            return proof
        }
    }

    private static let recentAnswer = OSAllocatedUnfairLock<(proof: DeviceOwnerProof, at: Date)?>(initialState: nil)
}
