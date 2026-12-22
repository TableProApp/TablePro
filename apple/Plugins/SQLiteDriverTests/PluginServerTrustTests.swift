import Foundation
import Security
import TableProPluginKit
import TableProTLSTestFixtures
import Testing

struct PluginServerTrustTests {
    private struct CAFiles {
        let directory: URL
        let serverNameCA: String
        let otherCA: String

        init() throws {
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("PluginServerTrustTests-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            serverNameCA = try Self.write(TLSTestFixtures.serverNameCACertificate, as: "server-name-ca.pem", in: directory)
            otherCA = try Self.write(TLSTestFixtures.caCertificate, as: "other-ca.pem", in: directory)
        }

        func remove() {
            try? FileManager.default.removeItem(at: directory)
        }

        private static func write(_ pem: String, as name: String, in directory: URL) throws -> String {
            let url = directory.appendingPathComponent(name)
            try TLSTestFixtures.data(pem).write(to: url)
            return url.path
        }
    }

    // `systemRoot` stands in for a root this Mac trusts: the leaves' CA becomes an anchor before the check runs.
    private func presented(_ leaf: String, systemRoot: Bool = false) throws -> SecTrust {
        let trust = try #require(TLSTestFixtures.serverTrust(leaf: leaf))
        if systemRoot {
            let der = TLSTestFixtures.der(TLSTestFixtures.serverNameCACertificate)
            let anchor = try #require(SecCertificateCreateWithData(nil, der as CFData))
            try #require(SecTrustSetAnchorCertificates(trust, [anchor] as CFArray) == errSecSuccess)
        }
        return trust
    }

    private func check(_ mode: SSLMode, caPath: String = "", serverName: String? = nil) throws -> PluginServerTrust {
        try #require(try PluginServerTrust.make(for: SSLConfiguration(mode: mode, caCertificatePath: caPath), serverName: serverName))
    }

    @Test("Verify CA with no CA certificate is refused before anything is dialed", arguments: ["", "   "])
    func verifyCANeedsItsCertificate(path: String) {
        let ssl = SSLConfiguration(mode: .verifyCa, caCertificatePath: path)
        #expect(throws: PluginServerTrustError.verifyCANeedsCertificate) {
            try PluginServerTrust.make(for: ssl, serverName: "db.example.com")
        }
        #expect(throws: PluginServerTrustError.verifyCANeedsCertificate) {
            try PluginServerTrust.requireAuthority(for: ssl)
        }
    }

    @Test("Verify Identity and the modes that check nothing need no CA certificate", arguments: SSLMode.allCases.filter { $0 != .verifyCa })
    func otherModesNeedNoAuthority(mode: SSLMode) throws {
        try PluginServerTrust.requireAuthority(for: SSLConfiguration(mode: mode))
    }

    @Test("A mode that checks no certificate gets no trust check", arguments: [SSLMode.disabled, .preferred, .required])
    func unverifiedModesGetNoCheck(mode: SSLMode) throws {
        let ssl = SSLConfiguration(mode: mode, caCertificatePath: "/nowhere/ca.pem")
        #expect(try PluginServerTrust.make(for: ssl, serverName: nil) == nil)
    }

    @Test("A CA certificate that cannot be read is refused")
    func unreadableAuthority() {
        let ssl = SSLConfiguration(mode: .verifyIdentity, caCertificatePath: "/nowhere/ca.pem")
        #expect(throws: PluginServerTrustError.unreadableCACertificate(path: "/nowhere/ca.pem")) {
            try PluginServerTrust.make(for: ssl, serverName: nil)
        }
    }

    // A tunneled Verify CA connection with a company CA, shown a certificate for another name from a root this Mac trusts.
    @Test("Verify CA refuses a certificate from a root this Mac trusts when the connection chose another CA")
    func verifyCATrustsOnlyTheChosenCA() throws {
        let files = try CAFiles()
        defer { files.remove() }
        let check = try check(.verifyCa, caPath: files.otherCA, serverName: "db.example.com")

        let refusal = check.refusal(
            of: try presented(TLSTestFixtures.loopbackServerCertificate, systemRoot: true),
            host: "127.0.0.1"
        )

        guard case .untrustedCertificate = refusal else {
            Issue.record("expected an untrusted certificate, got \(String(describing: refusal))")
            return
        }
    }

    @Test("Verify CA accepts a certificate from the chosen CA whatever name it carries")
    func verifyCAChecksTheChainOnly() throws {
        let files = try CAFiles()
        defer { files.remove() }
        let check = try check(.verifyCa, caPath: files.serverNameCA, serverName: "db.example.com")

        #expect(check.refusal(of: try presented(TLSTestFixtures.loopbackServerCertificate), host: "127.0.0.1") == nil)
    }

    @Test("Verify Identity behind a tunnel checks the server's name against the chosen CA")
    func verifyIdentityChecksTheServerName() throws {
        let files = try CAFiles()
        defer { files.remove() }
        let check = try check(.verifyIdentity, caPath: files.serverNameCA, serverName: "db.example.com")

        #expect(check.refusal(of: try presented(TLSTestFixtures.databaseServerCertificate), host: "127.0.0.1") == nil)
        let refusal = check.refusal(of: try presented(TLSTestFixtures.loopbackServerCertificate), host: "127.0.0.1")
        guard case .hostnameMismatch = refusal else {
            Issue.record("expected a host name mismatch, got \(String(describing: refusal))")
            return
        }
    }

    @Test("Verify Identity with a CA certificate refuses a root this Mac trusts")
    func verifyIdentityTrustsOnlyTheChosenCA() throws {
        let files = try CAFiles()
        defer { files.remove() }
        let check = try check(.verifyIdentity, caPath: files.otherCA)

        let refusal = check.refusal(
            of: try presented(TLSTestFixtures.databaseServerCertificate, systemRoot: true),
            host: "db.example.com"
        )

        #expect(refusal != nil)
    }

    @Test("Verify Identity without a CA certificate checks the dialed host against this Mac's roots")
    func verifyIdentityFallsBackToTheSystemRoots() throws {
        let check = try check(.verifyIdentity)

        let trusted = try presented(TLSTestFixtures.databaseServerCertificate, systemRoot: true)
        #expect(check.refusal(of: trusted, host: "db.example.com") == nil)
        let renamed = try presented(TLSTestFixtures.databaseServerCertificate, systemRoot: true)
        guard case .hostnameMismatch = check.refusal(of: renamed, host: "other.example.com") else {
            Issue.record("expected a host name mismatch")
            return
        }
        let untrusted = try presented(TLSTestFixtures.databaseServerCertificate)
        #expect(check.refusal(of: untrusted, host: "db.example.com") != nil)
    }
}
