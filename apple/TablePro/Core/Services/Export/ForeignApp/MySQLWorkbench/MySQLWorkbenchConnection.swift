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

    // Where a connection points as its store wrote it, which 26 copies from 8.0 unchanged: a socket with no path arrives
    // there as a server with no name.
    struct Endpoint: Equatable {
        let host: String
        let port: String
        let socket: String

        init(host: String?, port: String?, socket: String?) {
            self.host = host?.lowercased() ?? ""
            self.port = port ?? ""
            self.socket = socket ?? ""
        }
    }

    static let socketPathField = "localSocketPath"
    static let defaultHost = "localhost"
    static let defaultPort = 3_306
    static let defaultSocket = "/tmp/mysql.sock"
    // Sign-ins TablePro has no way to make, named so the review says why the row is unchecked.
    static let ldapType = "MySQL LDAP"
    static let kerberosType = "MySQL Kerberos"

    let sourceId: String?
    var settings: ExportableConnection
    let endpoint: Endpoint
    let groupPath: [String]
    var password: KeychainItem?
    var sshPassword: KeychainItem?
    var keyPassphrase: KeychainItem?
    var notes: [String] = []

    var keychainItems: [KeychainItem] {
        [password, sshPassword, keyPassphrase].compactMap { $0 }.filter { !$0.account.isEmpty }
    }

    func isSameConnection(as other: MySQLWorkbenchConnection) -> Bool {
        let isSameServer = settings.host.lowercased() == other.settings.host.lowercased()
            && settings.port == other.settings.port
            && settings.additionalFields?[Self.socketPathField] == other.settings.additionalFields?[Self.socketPathField]
        return settings.name == other.settings.name
            && (isSameServer || endpoint == other.endpoint)
            && Self.isSameWayIn(settings.type, other.settings.type)
            && settings.username == other.settings.username
            && settings.sshConfig?.host.lowercased() == other.settings.sshConfig?.host.lowercased()
            && settings.sshConfig?.port ?? 22 == other.settings.sshConfig?.port ?? 22
            && settings.sshConfig?.username == other.settings.sshConfig?.username
    }

    // 26 has one driver for both, so a different name is a way in that 8.0's copy lacks.
    private static func isSameWayIn(_ type: String, _ other: String) -> Bool {
        let plain: Set = ["MySQL", "MariaDB"]
        return type == other || (plain.contains(type) && plain.contains(other))
    }

    // 26's schema and the stricter TLS of the two.
    mutating func takeChanges(of other: MySQLWorkbenchConnection) {
        settings.database = other.settings.database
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
