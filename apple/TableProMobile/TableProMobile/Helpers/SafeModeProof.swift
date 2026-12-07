import Foundation
import TableProModels

// The proof levels ask the device owner to authenticate once a statement is confirmed, before it runs.
struct SafeModeProof {
    enum Outcome: Equatable {
        case passed
        case refused
        case unavailable

        // A refusal is the person's own cancel, so only a device that cannot ask has something to say.
        var error: AppError? {
            self == .unavailable ? SafeModeProof.unavailableError : nil
        }
    }

    private let authenticator: any DeviceOwnerAuthenticating

    init(authenticator: any DeviceOwnerAuthenticating = BiometricAuthService()) {
        self.authenticator = authenticator
    }

    func check(under level: SafeModeLevel) async -> Outcome {
        guard level.asksForProof else { return .passed }
        // Without a passcode the device can check nothing, and a level that asks for proof never runs unchecked.
        guard authenticator.proof != nil else { return .unavailable }
        let reason = String(localized: "Confirm it's you to run this on the database.")
        return await authenticator.authenticate(reason: reason) ? .passed : .refused
    }

    // For a caller off the main actor, such as a Shortcut.
    static func outcome(under level: SafeModeLevel) async -> Outcome {
        await SafeModeProof().check(under: level)
    }

    static var unavailableError: AppError {
        AppError(
            category: .permission,
            title: String(localized: "Passcode Required"),
            message: String(localized: "This connection's Safe Mode checks it's you before a statement runs, and this device has no passcode."),
            recovery: String(localized: "Set a passcode in Settings, or choose another Safe Mode level for the connection."),
            underlying: nil
        )
    }
}
