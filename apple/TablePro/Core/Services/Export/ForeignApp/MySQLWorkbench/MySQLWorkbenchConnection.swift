//
//  MySQLWorkbenchConnection.swift
//  TablePro
//

import Foundation
import TableProImport
import TableProPluginKit

struct MySQLWorkbenchConnection {
    struct KeychainItem: Equatable {
        let service: String
        let account: String
    }

    static let socketPathField = "localSocketPath"
    static let defaultHost = "localhost"
    static let defaultPort = 3_306

    let sourceId: String?
    var settings: ExportableConnection
    let groupPath: [String]
    var password: KeychainItem?
    var sshPassword: KeychainItem?
    var keyPassphrase: KeychainItem?
    var notes: [String] = []

    var keychainItems: [KeychainItem] {
        [password, sshPassword, keyPassphrase].compactMap { $0 }.filter { !$0.account.isEmpty }
    }

    func isSameConnection(as other: MySQLWorkbenchConnection) -> Bool {
        settings.name == other.settings.name
            && settings.host.lowercased() == other.settings.host.lowercased()
            && settings.port == other.settings.port
            && settings.username == other.settings.username
            && settings.additionalFields?[Self.socketPathField] == other.settings.additionalFields?[Self.socketPathField]
            && settings.sshConfig?.host.lowercased() == other.settings.sshConfig?.host.lowercased()
            && settings.sshConfig?.port ?? 22 == other.settings.sshConfig?.port ?? 22
            && settings.sshConfig?.username == other.settings.sshConfig?.username
    }

    mutating func keepStricterTLS(of other: MySQLWorkbenchConnection) {
        if Self.strictness(other.settings.sslConfig) > Self.strictness(settings.sslConfig) {
            settings.sslConfig = other.settings.sslConfig
        }
    }

    private static func strictness(_ ssl: ExportableSSLConfig?) -> Int {
        guard let ssl else { return 0 }
        // A mode the review does not know imports with TLS required.
        return PortableSSLMode.allCases.firstIndex(of: ssl.portableMode ?? .required) ?? 0
    }

    static func ssh(host: String, port: Int?, username: String, keyFile: String?) -> ExportableSSHConfig {
        ExportableSSHConfig(
            enabled: true,
            host: host,
            port: port,
            username: username,
            authMethod: keyFile == nil ? "Password" : "Private Key",
            privateKeyPath: keyFile.map(ForeignAppPathHelper.resolveKeyPath) ?? "",
            agentSocketPath: "",
            jumpHosts: nil,
            totpMode: nil,
            totpAlgorithm: nil,
            totpDigits: nil,
            totpPeriod: nil
        )
    }

    // `host`, `host:port` or `[v6]:port`; an address with more than one colon and no brackets has no port.
    static func splitPort(_ address: String) -> (host: String, port: Int?) {
        func unbracketed(_ host: some StringProtocol) -> String {
            host.hasPrefix("[") && host.hasSuffix("]") ? String(host.dropFirst().dropLast()) : String(host)
        }
        guard let colon = address.lastIndex(of: ":") else { return (unbracketed(address), nil) }
        let host = address[..<colon]
        guard host.hasSuffix("]") || !host.contains(":"),
              let port = UInt16(address[address.index(after: colon)...]) else { return (unbracketed(address), nil) }
        return (unbracketed(host), Int(port))
    }
}
