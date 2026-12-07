import LocalAuthentication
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
}
