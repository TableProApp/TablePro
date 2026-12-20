import Foundation
@testable import TableProMSSQLCore
import Testing

struct MSSQLFreeTDSServerEntryTests {
    private func entry(
        _ verification: MSSQLCertificateVerification,
        caCertificatePath: String? = nil
    ) throws -> MSSQLFreeTDSServerEntry {
        try MSSQLFreeTDSServerEntry(
            host: "db.corp.example",
            port: 1_433,
            encryption: .require,
            verification: verification,
            caCertificatePath: caCertificatePath
        )
    }

    // The system roots without a host name check pass a public certificate issued for any domain.
    @Test("Verify CA with no CA certificate is refused", arguments: [nil, "", "   "] as [String?])
    func chainOnlyNeedsItsOwnAuthority(path: String?) {
        #expect(throws: MSSQLFreeTDSConfigError.authorityRequired) {
            try entry(.chain, caCertificatePath: path)
        }
    }

    @Test("Verify CA trusts the CA certificate it was given and checks no host name")
    func chainOnlyWithItsOwnAuthority() throws {
        let written = try entry(.chain, caCertificatePath: "/Users/me/My Certs/corp-ca.pem")

        #expect(written.authorityPath == "/Users/me/My Certs/corp-ca.pem")
        #expect(written.text.contains("\tca file = /Users/me/My Certs/corp-ca.pem\n"))
        #expect(written.text.contains("\tcheck certificate hostname = no\n"))
    }

    @Test("Verify Identity with no CA certificate checks the host name against the system roots", arguments: [nil, "", "   "] as [String?])
    func identityFallsBackToTheSystemRoots(path: String?) throws {
        let written = try entry(.chainAndHostname, caCertificatePath: path)

        #expect(written.authorityPath == MSSQLFreeTDSConfig.systemTrustStorePath)
        #expect(written.text.contains("\tcheck certificate hostname = yes\n"))
    }

    @Test("Verify Identity trusts the CA certificate it was given")
    func identityWithItsOwnAuthority() throws {
        let written = try entry(.chainAndHostname, caCertificatePath: "/Users/me/corp-ca.pem")

        #expect(written.authorityPath == "/Users/me/corp-ca.pem")
        #expect(written.text.contains("\tcheck certificate hostname = yes\n"))
    }

    @Test("A mode that checks no certificate names no CA file, even when the connection carries one")
    func unverifiedNamesNoAuthority() throws {
        let written = try entry(.none, caCertificatePath: "/Users/me/corp-ca.pem")

        #expect(written.authorityPath == nil)
        #expect(written.text.contains("\tca file = \n"))
        #expect(written.text.contains("\tcheck certificate hostname = no\n"))
    }
}
