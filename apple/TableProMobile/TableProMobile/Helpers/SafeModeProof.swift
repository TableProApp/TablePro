import Foundation
import TableProModels

// The proof levels ask the device owner to authenticate once a statement is confirmed, before it runs.
struct SafeModeProof {
    enum Outcome: Equatable {
        case passed
        case refused
        case unavailable
        case readOnly

        // A refusal is the person's own cancel, so it has nothing to say.
        var error: AppError? {
            switch self {
            case .unavailable: SafeModeProof.unavailableError
            case .readOnly: SafeModeProof.readOnlyError
            case .passed, .refused: nil
            }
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

    // A write reads the level again once the proof is in: another window or a sync pull can make it Read-Only meanwhile.
    func checkWrite(under level: () -> SafeModeLevel) async -> Outcome {
        let outcome = await check(under: level())
        guard outcome == .passed, level().blocksWrites else { return outcome }
        return .readOnly
    }

    // For a caller off the main actor, such as a Shortcut.
    static func outcome(under level: SafeModeLevel) async -> Outcome {
        await SafeModeProof().check(under: level)
    }

    static var readOnlyError: AppError {
        AppError(
            category: .permission,
            title: String(localized: "Connection Is Read-Only"),
            message: String(localized: "Safe Mode on this connection changed to Read-Only, so nothing was changed."),
            recovery: nil,
            underlying: nil
        )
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
