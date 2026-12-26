import Foundation

// The Oracle fields a saved connection keeps. Their keys and values are stored, so they never change.
nonisolated enum OracleConnectionOptions {
    enum IdentifierMode: String, Sendable, Codable, CaseIterable {
        case service
        case sid
    }

    enum Role: String, Sendable, Codable, CaseIterable {
        case normal
        case sysdba
        case sysoper
    }

    // The levels `SQLNET.ENCRYPTION_CLIENT` has. Oracle's own clients default to `accepted`: a server that merely
    // permits encryption stays in clear text, and one that requires it negotiates AES.
    enum NetworkEncryption: String, Sendable, Codable, CaseIterable {
        case rejected
        case accepted
        case requested
        case required
    }

    enum AdditionalFieldKey {
        static let connectionType = "oracleConnectionType"
        static let serviceName = "oracleServiceName"
        static let sid = "oracleSID"
        static let role = "oracleRole"
        static let networkEncryption = "oracleNetworkEncryption"
        static let connectTimeoutMilliseconds = "connectTimeoutMilliseconds"
        static let connectTimeoutSeconds = "connectTimeoutSeconds"
    }

    static let defaultLoginTimeoutSeconds: Double = 30

    static func identifierMode(from fields: [String: String]) -> IdentifierMode {
        IdentifierMode(rawValue: fields[AdditionalFieldKey.connectionType] ?? "") ?? .service
    }

    static func identifier(from fields: [String: String], database: String) -> String {
        let key = identifierMode(from: fields) == .sid ? AdditionalFieldKey.sid : AdditionalFieldKey.serviceName
        let chosen = fields[key] ?? ""
        return chosen.isEmpty ? database : chosen
    }

    static func role(from fields: [String: String]) -> Role {
        Role(rawValue: fields[AdditionalFieldKey.role] ?? "") ?? .normal
    }

    static func networkEncryption(from fields: [String: String]) -> NetworkEncryption {
        NetworkEncryption(rawValue: fields[AdditionalFieldKey.networkEncryption] ?? "") ?? .accepted
    }

    static func loginTimeoutSeconds(from fields: [String: String]) -> Double {
        if let milliseconds = positiveNumber(fields[AdditionalFieldKey.connectTimeoutMilliseconds]) {
            return max(0.001, milliseconds / 1_000)
        }
        return positiveNumber(fields[AdditionalFieldKey.connectTimeoutSeconds]) ?? defaultLoginTimeoutSeconds
    }

    private static func positiveNumber(_ value: String?) -> Double? {
        guard let value, let number = Double(value), number > 0, number.isFinite else { return nil }
        return min(number, Double(Int32.max))
    }
}
