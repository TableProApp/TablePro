import Foundation
import TableProFFI
import TableProPluginKit

nonisolated enum OracleEngineSettings {
    static let driverId = "oracle"

    static func options(for config: DriverConnectionConfig, clientVersion: String) throws -> EngineOptions {
        let fields = config.additionalFields
        let tunnelled = config.tunneledServerName
        let host = tunnelled ?? config.host
        return EngineOptions(
            driverId: driverId,
            host: host,
            port: try port(tunnelled == nil ? config.port : realPort(behind: config)),
            tunnelPort: tunnelled == nil ? nil : try port(config.port),
            username: config.username,
            database: OracleConnectionOptions.identifier(from: fields, database: config.database),
            tls: try tls(for: config.ssl, serverName: tunnelled),
            oracle: login(from: fields),
            connectTimeoutMs: UInt64(OracleConnectionOptions.loginTimeoutSeconds(from: fields) * 1_000),
            statementTimeoutMs: nil,
            clientVersion: clientVersion
        )
    }

    static func login(from fields: [String: String]) -> OracleLoginRecord {
        OracleLoginRecord(
            namesSid: OracleConnectionOptions.identifierMode(from: fields) == .sid,
            role: role(OracleConnectionOptions.role(from: fields)),
            encryption: encryption(OracleConnectionOptions.networkEncryption(from: fields))
        )
    }

    static func tls(for ssl: SSLConfiguration, serverName: String?) throws -> TlsSettings {
        let mode = tlsMode(for: ssl.mode)
        guard mode != .disable else {
            return TlsSettings(mode: .disable, caFile: nil, clientCertificate: nil, clientKey: nil, serverName: nil)
        }
        if ssl.mode == .verifyCa, path(ssl.caCertificatePath) == nil {
            throw OracleEngineError(.certificateAuthorityRequired)
        }
        return TlsSettings(
            mode: mode,
            caFile: ssl.verifiesCertificate ? try readable(ssl.caCertificatePath, .certificateAuthority) : nil,
            clientCertificate: try readable(ssl.clientCertificatePath, .clientCertificate),
            clientKey: try readable(ssl.clientKeyPath, .clientKey),
            serverName: serverName
        )
    }

    // Preferred has always connected in plain TCP here, and the SSL settings say so.
    static func tlsMode(for mode: SSLMode) -> TlsModeTag {
        switch mode {
        case .disabled, .preferred: .disable
        case .required: .require
        case .verifyCa: .verifyCa
        case .verifyIdentity: .verifyFull
        }
    }

    // Only the Mac says which port a tunnel leads to. It shows in messages alone.
    private static func realPort(behind config: DriverConnectionConfig) -> Int {
        config.additionalFields["preTunnelPort"].flatMap { Int($0) } ?? config.port
    }

    private static func port(_ value: Int) throws -> UInt16 {
        guard let port = UInt16(exactly: value), port > 0 else {
            throw OracleEngineError(.connectionFailed(String(localized: "Failed to establish connection")))
        }
        return port
    }

    private static func path(_ path: String) -> String? {
        path.isEmpty ? nil : path
    }

    private static func readable(_ file: String, _ field: OracleCertificateField) throws -> String? {
        guard let file = path(file) else { return nil }
        guard FileManager.default.isReadableFile(atPath: file) else {
            throw OracleEngineError(.certificateUnavailable(field, path: file))
        }
        return file
    }

    private static func role(_ role: OracleConnectionOptions.Role) -> OracleRoleTag {
        switch role {
        case .normal: .normal
        case .sysdba: .sysDba
        case .sysoper: .sysOper
        }
    }

    private static func encryption(_ level: OracleConnectionOptions.NetworkEncryption) -> OracleEncryptionTag {
        switch level {
        case .rejected: .rejected
        case .accepted: .accepted
        case .requested: .requested
        case .required: .required
        }
    }
}
