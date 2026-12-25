import Foundation
import TableProModels

// The model stores the Mac's Preferred as .require plus isMacPreferred.
nonisolated enum SSLModeChoice: Hashable, Sendable {
    case disable
    case preferred
    case require
    case verifyCa
    case verifyFull

    init(_ configuration: SSLConfiguration) {
        self = configuration.isMacPreferred ? .preferred : Self(configuration.mode)
    }

    init(_ mode: SSLConfiguration.SSLMode) {
        switch mode {
        case .disable: self = .disable
        case .require: self = .require
        case .verifyCa: self = .verifyCa
        case .verifyFull: self = .verifyFull
        }
    }

    static let allChoices: [SSLModeChoice] = [.disable, .preferred, .require, .verifyCa, .verifyFull]

    static func oracleChoices(offersVerifyCa: Bool) -> [SSLModeChoice] {
        allChoices.filter { $0 != .verifyCa || offersVerifyCa }
    }

    // A verify mode shows only when a synced record already holds it.
    static func mssqlChoices(storedVerifyMode: SSLModeChoice?) -> [SSLModeChoice] {
        [.disable, .preferred, .require] + allChoices.filter { $0 == storedVerifyMode && ($0 == .verifyCa || $0 == .verifyFull) }
    }

    var title: String {
        switch self {
        case .disable: String(localized: "Disabled")
        case .preferred: String(localized: "Preferred")
        case .require: String(localized: "sslMode.required", defaultValue: "Required", comment: "An SSL or encryption mode")
        case .verifyCa: String(localized: "Verify CA")
        case .verifyFull: String(localized: "Verify Identity")
        }
    }

    var mode: SSLConfiguration.SSLMode {
        switch self {
        case .disable: .disable
        case .preferred, .require: .require
        case .verifyCa: .verifyCa
        case .verifyFull: .verifyFull
        }
    }

    func applied(to configuration: SSLConfiguration) -> SSLConfiguration {
        switch self {
        case .preferred:
            return Self.rebuilt(configuration, isMacPreferred: true)
        // The flag has no setter, and .require over .require fires no didSet to clear it.
        case .require where configuration.isMacPreferred:
            return Self.rebuilt(configuration, isMacPreferred: false)
        default:
            var configuration = configuration
            configuration.mode = mode
            return configuration
        }
    }

    private static func rebuilt(_ configuration: SSLConfiguration, isMacPreferred: Bool) -> SSLConfiguration {
        SSLConfiguration(
            mode: .require,
            caCertificatePath: configuration.caCertificatePath,
            clientCertificatePath: configuration.clientCertificatePath,
            clientKeyPath: configuration.clientKeyPath,
            isMacPreferred: isMacPreferred
        )
    }
}
