import CDameng
import Foundation
import Security
import TableProPluginKit
import TableProTLSClientIdentity

// Security objects are immutable once built, so the value crosses to the connection queue as it is.
struct DamengTLSSettings: @unchecked Sendable {
    let mode: Int32
    let serverName: String?
    let anchors: [SecCertificate]?
    let identity: SecIdentity?
    let chain: [SecCertificate]

    init(_ ssl: SSLConfiguration, serverName: String?) throws {
        self.serverName = serverName
        switch ssl.mode {
        case .disabled: mode = Int32(TP_DM_TLS_DISABLED)
        case .preferred: mode = Int32(TP_DM_TLS_PREFERRED)
        case .required: mode = Int32(TP_DM_TLS_REQUIRED)
        case .verifyCa: mode = Int32(TP_DM_TLS_VERIFY_CA)
        case .verifyIdentity: mode = Int32(TP_DM_TLS_VERIFY_IDENTITY)
        }
        let caPath = ssl.caCertificatePath.trimmingCharacters(in: .whitespaces)
        switch ssl.mode {
        case .verifyCa, .verifyIdentity:
            if caPath.isEmpty {
                guard ssl.mode == .verifyIdentity else {
                    throw DamengError(message: String(localized: "Verify CA needs a CA certificate file."))
                }
                anchors = nil
            } else {
                anchors = try Self.anchors(at: caPath)
            }
        case .disabled, .preferred, .required:
            anchors = nil
        }
        guard ssl.mode != .disabled else {
            identity = nil
            chain = []
            return
        }
        let certificatePath = ssl.clientCertificatePath.trimmingCharacters(in: .whitespaces)
        let keyPath = ssl.clientKeyPath.trimmingCharacters(in: .whitespaces)
        guard !certificatePath.isEmpty else {
            identity = nil
            chain = []
            return
        }
        guard !keyPath.isEmpty else {
            throw DamengError(message: String(localized: "A client certificate needs its private key file."))
        }
        do {
            let credential = try TLSClientIdentity.credential(
                certificateFile: URL(fileURLWithPath: certificatePath),
                privateKeyFile: URL(fileURLWithPath: keyPath)
            )
            identity = credential.identity
            chain = (credential.certificates as? [SecCertificate]) ?? []
        } catch let failure as TLSClientIdentityError {
            throw DamengError(message: failure.message(certificatePath: certificatePath, keyPath: keyPath))
        }
    }

    // A CA file may hold several roots, as a bundle does; each one is trusted.
    private static func anchors(at path: String) throws -> [SecCertificate] {
        let unreadable = DamengError(message: String(
            format: String(localized: "The CA certificate at %@ could not be read as a PEM or DER certificate."),
            path
        ))
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)) else { throw unreadable }
        let endMarker = "-----END CERTIFICATE-----"
        let ders: [Data]
        if let text = String(data: data, encoding: .utf8), text.contains(endMarker) {
            ders = text.components(separatedBy: endMarker).dropLast().compactMap {
                PEMCertificateDecoder.firstCertificateDER(inPEM: $0 + endMarker)
            }
        } else {
            ders = [data]
        }
        let certificates = ders.compactMap { SecCertificateCreateWithData(nil, $0 as CFData) }
        guard !certificates.isEmpty, certificates.count == ders.count else { throw unreadable }
        return certificates
    }

    static func refusalMessage(_ refusal: Int32, detail: String?) -> String? {
        switch refusal {
        case Int32(TP_DM_TLS_REFUSAL_SERVER_HAS_NO_TLS):
            return String(localized: """
                The Dameng server does not offer TLS, and this connection's SSL mode requires it. Set ENABLE_ENCRYPT \
                to 1 on the server, or set the SSL mode to Preferred.
                """)
        case Int32(TP_DM_TLS_REFUSAL_SERVER_REQUIRES_TLS):
            return String(localized: "The Dameng server requires TLS. Set the SSL mode to Preferred or higher.")
        case Int32(TP_DM_TLS_REFUSAL_AUTHENTICATION_ONLY):
            return String(localized: """
                The Dameng server uses TLS only to check certificates (ENABLE_ENCRYPT 2), so the session would not be \
                encrypted. Set ENABLE_ENCRYPT to 1 on the server, or set the SSL mode to Preferred.
                """)
        case Int32(TP_DM_TLS_REFUSAL_UNSUPPORTED_ENCRYPTION):
            return String(localized: """
                The Dameng server asks for an encryption TablePro does not support: GMSSL or a COMM_ENCRYPT_NAME \
                cipher. Use ENABLE_ENCRYPT 1 with TLS instead.
                """)
        case Int32(TP_DM_TLS_REFUSAL_CERTIFICATE):
            let reason = detail ?? String(localized: "The certificate is not trusted.")
            return String(format: String(localized: "The Dameng server certificate was not accepted: %@"), reason)
        default:
            return nil
        }
    }
}
