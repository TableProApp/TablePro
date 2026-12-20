//
//  LibPQConnectionString.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProSQLQuoting
import TableProTLSClientIdentity

internal struct LibPQConnectTimeout: Equatable, Sendable {
    static let defaultMilliseconds = 10_000
    static let maximumMilliseconds = 3_600_000

    let milliseconds: Int

    init(additionalFields: [String: String]) {
        milliseconds = Self.resolve(additionalFields: additionalFields)
    }

    init(milliseconds: Int) {
        self.milliseconds = min(max(milliseconds, 1), Self.maximumMilliseconds)
    }

    var nativeSeconds: Int {
        (milliseconds + 999) / 1_000
    }

    private static func resolve(additionalFields: [String: String]) -> Int {
        if let rawMilliseconds = additionalFields["connectTimeoutMilliseconds"],
           let parsedMilliseconds = Int64(rawMilliseconds.trimmingCharacters(in: .whitespaces)) {
            return clamp(parsedMilliseconds)
        }
        if let rawSeconds = additionalFields["connectTimeoutSeconds"],
           let parsedSeconds = Int64(rawSeconds.trimmingCharacters(in: .whitespaces)) {
            let multiplied = parsedSeconds.multipliedReportingOverflow(by: 1_000)
            let milliseconds = multiplied.overflow
                ? (parsedSeconds < 0 ? Int64.min : Int64.max)
                : multiplied.partialValue
            return clamp(milliseconds)
        }
        return defaultMilliseconds
    }

    private static func clamp(_ milliseconds: Int64) -> Int {
        Int(min(max(milliseconds, 1), Int64(maximumMilliseconds)))
    }
}

// One absolute instant for the TCP, TLS and sign-in steps and the bootstrap queries, so no catalog probe gets the full
// timeout again.
internal struct LibPQConnectDeadline: Equatable, Sendable {
    private let expiresAtMicroseconds: Int64

    init(timeout: LibPQConnectTimeout, nowMicroseconds: Int64) {
        expiresAtMicroseconds = nowMicroseconds + Int64(timeout.milliseconds) * 1_000
    }

    func remainingMicroseconds(nowMicroseconds: Int64) -> Int64? {
        let remaining = expiresAtMicroseconds - nowMicroseconds
        return remaining > 0 ? remaining : nil
    }

    func nextPollDeadline(nowMicroseconds: Int64, maximumSliceMicroseconds: Int64) -> Int64? {
        guard remainingMicroseconds(nowMicroseconds: nowMicroseconds) != nil else { return nil }
        return min(expiresAtMicroseconds, nowMicroseconds + maximumSliceMicroseconds)
    }
}

// Where libpq takes the roots it checks the server's certificate against.
internal enum LibPQRootCertificateSource: Equatable, Sendable {
    case caFile(String)
    case libpqDefault
    case systemTrustAnchors
}

internal enum LibPQConnectionString {
    static let clientEncoding = "UTF8"

    private static let clientEncodingNames: Set<String> = ["UTF8", "UNICODE"]

    static let sessionApplicationName = "TablePro"
    static let metadataApplicationName = "TablePro Metadata"

    // Left to the kernel, macOS sends the first keepalive after 7,200 s of idle, while an AWS Network Load Balancer drops
    // an idle flow after 350 s and an Azure Load Balancer silently after 4 minutes. These keep a parked session's flow
    // open and find a dead peer about 90 s after the last traffic. No `tcp_user_timeout`: macOS has no
    // `TCP_USER_TIMEOUT`, so libpq accepts it and changes nothing.
    static let keepaliveParameters: [(String, String)] = [
        ("keepalives", "1"),
        ("keepalives_idle", "60"),
        ("keepalives_interval", "10"),
        ("keepalives_count", "3")
    ]

    static func build(
        host: String,
        port: Int,
        user: String,
        password: String?,
        database: String,
        sslConfig: SSLConfiguration,
        options: String?,
        applicationName: String? = nil,
        connectTimeoutSeconds: Int? = nil,
        kerberos: LibPQKerberosSignIn? = nil,
        serverName: String? = nil,
        systemTrustAnchorsPath: String? = nil,
        directTLS: Bool = false
    ) throws -> String {
        var parameters: [(String, String)] = []
        if let serverName, !serverName.isEmpty, serverName != host, isAddressLiteral(host) {
            // libpq checks the certificate, sends SNI and names the GSS service after host, and dials hostaddr, where
            // the tunnel listens.
            parameters.append(contentsOf: [("host", serverName), ("hostaddr", host)])
        } else {
            parameters.append(("host", host))
        }
        if host.hasPrefix("/") {
            // An inherited PGHOSTADDR would otherwise send a socket connection over TCP.
            parameters.append(("hostaddr", ""))
        }
        parameters.append(contentsOf: [
            ("port", String(port)),
            ("dbname", database)
        ])

        if !user.isEmpty {
            parameters.append(("user", user))
        }
        if let password, !password.isEmpty {
            parameters.append(("password", password))
        }
        // libpq reads ~/.pgpass itself whenever no password is given, so the app's own reader behind Use ~/.pgpass
        // stays the only route to it.
        parameters.append(("passfile", unreadablePassfile))
        if let connectTimeoutSeconds {
            parameters.append(("connect_timeout", String(max(connectTimeoutSeconds, 1))))
        }
        parameters.append(contentsOf: keepaliveParameters)

        parameters.append(("sslmode", LibPQSSLMapping.sslmode(for: sslConfig.mode)))
        if directTLS, allowsDirectTLS(sslConfig: sslConfig, kerberos: kerberos) {
            parameters.append(("sslnegotiation", "direct"))
        }
        if let kerberos {
            parameters.append(("gssencmode", kerberos.gssEncryptionMode))
        } else {
            // libpq defaults to prefer, and the macOS GSS framework reports a credential even with
            // no ticket, so every other sign-in would first try GSS encryption. It also refuses GSS
            // authentication, which could pick up the ticket another connect is signing in with.
            parameters.append(contentsOf: [("gssencmode", "disable"), ("require_auth", "!gss")])
        }
        if sslConfig.verifiesCertificate, !sslConfig.caCertificatePath.isEmpty {
            parameters.append(("sslrootcert", sslConfig.caCertificatePath))
        } else if sslConfig.verifiesHostname, let systemTrustAnchorsPath {
            parameters.append(("sslrootcert", systemTrustAnchorsPath))
        }
        if !sslConfig.clientCertificatePath.isEmpty {
            parameters.append(("sslcert", sslConfig.clientCertificatePath))
        }
        if !sslConfig.clientKeyPath.isEmpty {
            guard !LibPQClientKeyRule.namesEngine(clientKeyPath: sslConfig.clientKeyPath, sslEnabled: sslConfig.isEnabled) else {
                throw LibPQPluginError(message: LibPQClientKeyRule.refusalMessage, sqlState: nil, detail: nil)
            }
            parameters.append(("sslkey", sslConfig.clientKeyPath))
        }

        parameters.append(("client_encoding", clientEncoding))
        if let applicationName, !applicationName.isEmpty, !namesApplication(options) {
            parameters.append(("fallback_application_name", applicationName))
        }
        if let options, !options.isEmpty {
            parameters.append(("options", options))
        }

        var pairs: [String] = []
        for (keyword, value) in parameters {
            let quoted: String
            do {
                quoted = try ConnectionStringQuoting.libpqValue(value)
            } catch {
                throw LibPQPluginError(
                    message: String(
                        format: String(localized: "The %@ setting holds a NUL character, which a PostgreSQL connection cannot carry."),
                        keyword
                    ),
                    sqlState: nil,
                    detail: nil
                )
            }
            pairs.append("\(keyword)=\(quoted)")
        }
        return pairs.joined(separator: " ")
    }

    // libpq refuses direct TLS under a mode that may fall back to plaintext, and GSS encryption negotiates first.
    static func allowsDirectTLS(sslConfig: SSLConfiguration, kerberos: LibPQKerberosSignIn?) -> Bool {
        guard kerberos == nil else { return false }
        switch sslConfig.mode {
        case .required, .verifyCa, .verifyIdentity: return true
        case .disabled, .preferred: return false
        }
    }

    // Nothing can exist under a device file, so libpq finds no file there and says nothing.
    static let unreadablePassfile = "/dev/null/pgpass"

    // Nil when the mode checks no certificate. Verify CA never takes this Mac's roots: it would accept any server with a
    // public certificate, which libpq refuses for sslrootcert=system. A `~/.postgresql/root.crt` keeps libpq's default.
    static func rootCertificateSource(
        for sslConfig: SSLConfiguration,
        host: String,
        environment: [String: String] = ProcessInfo.processInfo.environment,
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> LibPQRootCertificateSource? {
        guard sslConfig.verifiesCertificate else { return nil }
        guard sslConfig.caCertificatePath.isEmpty else { return .caFile(sslConfig.caCertificatePath) }
        return LibPQSystemTrustRule.usesSystemTrustAnchors(
            verifiesHostname: sslConfig.verifiesHostname,
            caCertificatePath: sslConfig.caCertificatePath,
            host: host,
            environment: environment,
            fileExists: fileExists
        ) ? .systemTrustAnchors : .libpqDefault
    }

    static func defaultRootCertificatePath(environment: [String: String]) -> String {
        LibPQSystemTrustRule.defaultRootCertificatePath(environment: environment)
    }

    private static func isAddressLiteral(_ host: String) -> Bool {
        var ipv4 = in_addr()
        var ipv6 = in6_addr()
        return inet_pton(AF_INET, host, &ipv4) == 1 || inet_pton(AF_INET6, host, &ipv6) == 1
    }

    static func applicationName(forPurpose purpose: String?) -> String {
        purpose == "metadata" ? metadataApplicationName : sessionApplicationName
    }

    // libpq applies `fallback_application_name` over an `application_name` set in `options`, so a name the user gave the
    // session there keeps the fallback out.
    static func namesApplication(_ options: String?) -> Bool {
        guard let options else { return false }
        return settingNames(in: options).contains("application_name")
    }

    // Spelled the way the server reads a name: any case, `-` and `_` alike. Only the names, because a value such as
    // `search_path=application_name` assigns something else.
    static func settingNames(in options: String) -> [String] {
        let tokens = options.split(whereSeparator: \.isWhitespace).map(String.init)
        var names: [String] = []
        var index = tokens.startIndex
        while index < tokens.endIndex {
            let token = tokens[index]
            let assignment: String?
            if token == "-c" {
                index += 1
                assignment = index < tokens.endIndex ? tokens[index] : nil
            } else if token.hasPrefix("--") {
                assignment = String(token.dropFirst(2))
            } else if token.hasPrefix("-c") {
                assignment = String(token.dropFirst(2))
            } else {
                assignment = nil
            }
            if let assignment, let name = assignment.split(separator: "=", maxSplits: 1).first {
                names.append(name.lowercased().replacingOccurrences(of: "-", with: "_"))
            }
            index += 1
        }
        return names
    }

    static func isClientEncoding(reportedByServer reported: String?) -> Bool {
        guard let reported else { return false }
        return clientEncodingNames.contains(reported.uppercased())
    }
}
