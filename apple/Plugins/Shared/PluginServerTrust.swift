import Foundation
import Security
import TableProPluginKit

nonisolated enum PluginServerTrustError: Error, LocalizedError, Equatable, Sendable {
    case verifyCANeedsCertificate
    case unreadableCACertificate(path: String)

    var errorDescription: String? {
        switch self {
        case .verifyCANeedsCertificate:
            return String(localized: """
                Verify CA needs a CA certificate. In the connection's SSL/TLS settings, choose the CA certificate \
                that signed the server's certificate, or set SSL Mode to Verify Identity.
                """)
        case .unreadableCACertificate(let path):
            return String(
                format: String(localized: "The CA certificate at %@ could not be read as a PEM or DER certificate."),
                path
            )
        }
    }
}

// Verify CA checks no name, so the CA file the user chose is all that ties a certificate to their server. It is the
// only anchor, and without one the mode is refused: this Mac's roots would pass a certificate for any domain.
nonisolated struct PluginServerTrust: Sendable, Equatable {
    let anchorCertificate: Data?
    let checksHostname: Bool
    // Behind a tunnel the URL names its loopback forward, so the certificate is checked against this name instead.
    let serverName: String?

    static func requireAuthority(for ssl: SSLConfiguration) throws {
        guard ssl.mode == .verifyCa, ssl.caCertificatePath.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        throw PluginServerTrustError.verifyCANeedsCertificate
    }

    // Nil for a mode that checks no certificate.
    static func make(for ssl: SSLConfiguration, serverName: String?) throws -> PluginServerTrust? {
        guard ssl.verifiesCertificate else { return nil }
        try requireAuthority(for: ssl)
        let path = ssl.caCertificatePath.trimmingCharacters(in: .whitespaces)
        return PluginServerTrust(
            anchorCertificate: path.isEmpty ? nil : try anchor(at: path),
            checksHostname: ssl.verifiesHostname,
            serverName: serverName.flatMap { $0.isEmpty ? nil : $0 }
        )
    }

    // `host` is the one the request dialed. Nil when the certificate passes.
    func refusal(of trust: SecTrust, host: String) -> SSLHandshakeError? {
        if let anchorCertificate {
            guard let anchor = SecCertificateCreateWithData(nil, anchorCertificate as CFData) else {
                return .untrustedCertificate(serverMessage: "")
            }
            if let refusal = Self.refusal(of: SecTrustSetAnchorCertificates(trust, [anchor] as CFArray))
                ?? Self.refusal(of: SecTrustSetAnchorCertificatesOnly(trust, true)) {
                return refusal
            }
        }
        let name = checksHostname ? (serverName ?? host) as CFString : nil
        if let refusal = Self.refusal(of: SecTrustSetPolicies(trust, SecPolicyCreateSSL(true, name))) {
            return refusal
        }
        var error: CFError?
        guard !SecTrustEvaluateWithError(trust, &error) else { return nil }
        let message = error.map { CFErrorCopyDescription($0) as String } ?? ""
        guard let error, CFErrorGetCode(error) == Int(errSecHostNameMismatch) else {
            return .untrustedCertificate(serverMessage: message)
        }
        return .hostnameMismatch(serverMessage: message)
    }

    private static func refusal(of status: OSStatus) -> SSLHandshakeError? {
        guard status != errSecSuccess else { return nil }
        return .untrustedCertificate(serverMessage: SecCopyErrorMessageString(status, nil) as String? ?? "OSStatus \(status)")
    }

    private static func anchor(at path: String) throws -> Data {
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let der = PEMCertificateDecoder.certificateDER(from: data),
              SecCertificateCreateWithData(nil, der as CFData) != nil
        else {
            throw PluginServerTrustError.unreadableCACertificate(path: path)
        }
        return der
    }
}
