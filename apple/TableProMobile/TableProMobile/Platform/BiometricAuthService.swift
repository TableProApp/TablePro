import Foundation
import LocalAuthentication
import os
import TableProLogRedaction
import TableProUIModels

@MainActor
protocol DeviceOwnerAuthenticating {
    var availability: BiometricAuthService.Availability { get }
    // What `authenticate` asks for here; nil when the device has no passcode, so it can ask for nothing.
    var proof: DeviceOwnerProof? { get }
    func authenticate(reason: String) async -> Bool
}

@MainActor
final class BiometricAuthService: DeviceOwnerAuthenticating {
    enum Availability: Sendable {
        case unavailable
        case faceID
        case touchID
        case opticID
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "BiometricAuth")

    var availability: Availability {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            return .unavailable
        }
        switch context.biometryType {
        case .faceID: return .faceID
        case .touchID: return .touchID
        case .opticID: return .opticID
        case .none: return .unavailable
        @unknown default: return .unavailable
        }
    }

    // Biometry counts only where a biometric evaluation would run: not enrolled or locked out, the prompt asks for the
    // passcode alone.
    var proof: DeviceOwnerProof? {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else { return nil }
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) else {
            return DeviceOwnerProof(biometry: nil, secret: .passcode)
        }
        let biometry: DeviceOwnerProof.Biometry? = switch context.biometryType {
        case .faceID: .faceID
        case .touchID: .touchID
        case .opticID: .opticID
        case .none: nil
        @unknown default: nil
        }
        return DeviceOwnerProof(biometry: biometry, secret: .passcode)
    }

    func authenticate(reason: String) async -> Bool {
        let context = LAContext()
        context.localizedFallbackTitle = String(localized: "Use Passcode")
        do {
            return try await context.evaluatePolicy(
                .deviceOwnerAuthentication,
                localizedReason: reason
            )
        } catch let error as LAError where error.code == .userCancel || error.code == .appCancel || error.code == .systemCancel {
            return false
        } catch {
            Self.logger.warning("Biometric auth failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
            return false
        }
    }
}
