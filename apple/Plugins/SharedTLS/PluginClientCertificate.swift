import Foundation
import TableProPluginKit
import TableProTLSClientIdentity

nonisolated struct PluginClientCertificateError: LocalizedError, Equatable {
    let message: String

    var errorDescription: String? { message }

    static let needsKey = PluginClientCertificateError(message: String(localized: """
        A client certificate needs its client key. In the connection's SSL/TLS settings, choose the client key, or \
        clear the client certificate.
        """))
}

// The certificate and key the connection names, ready to answer a server that asks for one.
nonisolated enum PluginClientCertificate {
    // Nil when the connection names none, or opens no TLS to send it on.
    static func credential(for ssl: SSLConfiguration) throws -> URLCredential? {
        let certificatePath = ssl.clientCertificatePath.trimmingCharacters(in: .whitespaces)
        let keyPath = ssl.clientKeyPath.trimmingCharacters(in: .whitespaces)
        guard ssl.isEnabled, !certificatePath.isEmpty else { return nil }
        guard !keyPath.isEmpty else { throw PluginClientCertificateError.needsKey }
        do {
            return try TLSClientIdentity.credential(
                certificateFile: URL(fileURLWithPath: certificatePath),
                privateKeyFile: URL(fileURLWithPath: keyPath)
            )
        } catch let failure as TLSClientIdentityError {
            throw PluginClientCertificateError(
                message: failure.message(certificatePath: certificatePath, keyPath: keyPath)
            )
        }
    }
}
