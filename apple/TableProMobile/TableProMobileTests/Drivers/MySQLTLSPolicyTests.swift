import Foundation
@testable import TableProMobile
import TableProModels
import TableProMySQLCore
import TableProPluginKit
import TableProTLSTestFixtures
import Testing

// Against the Connector/C 3.4.4 the app links. The fixture certificate names localhost and 127.0.0.1.
@Suite(.timeLimit(.minutes(1)))
struct MySQLTLSPolicyTests {
    private static let password = "plain-password"
    private static var otherName: FakeMySQLServer.Identity {
        FakeMySQLServer.Identity(certificate: TLSTestFixtures.otherNameServerCertificate, key: TLSTestFixtures.otherNameServerKey)
    }

    @Test("Required refuses a server without TLS before the password, even one that asks for it in cleartext")
    func requiredRefusesPlaintextServer() async throws {
        let server = try FakeMySQLServer(identity: nil, asksForCleartext: true)
        defer { server.close() }
        async let session = server.serveOneSession()

        let error = await #expect(throws: SSLHandshakeError.self) {
            try await driver(port: server.port, ssl: DriverSSLConfiguration(mode: .require)).connect()
        }

        guard case .serverRequiresPlaintext = error else {
            Issue.record("Expected serverRequiresPlaintext, got \(String(describing: error))")
            return
        }
        let served = await session
        #expect(!served.sawLogin)
        #expect(served.cleartextPassword == nil)
        #expect(!served.sawInPlaintext(Self.password))
    }

    // Preferred asks for TLS outright first, so a server without it sees one attempt end before the sign-in.
    @Test("Preferred still signs in to a server without TLS, in plaintext")
    func preferredFallsBackToPlaintext() async throws {
        let server = try FakeMySQLServer(identity: nil)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)
        let driver = driver(port: server.port, ssl: DriverSSLConfiguration(mode: .require, isPreferred: true))

        try await driver.connect()
        try await driver.disconnect()

        let served = await sessions
        #expect(!served[0].sawLogin)
        #expect(!served[1].encrypted)
        #expect(served[1].loggedIn)
    }

    // A server, or anyone who strips TLS on the way, can ask for the password as typed; the mysql client refuses.
    @Test(
        "Disabled and Preferred refuse a server without TLS that asks for the password in plain text",
        arguments: [DriverSSLConfiguration.disabled, DriverSSLConfiguration(mode: .require, isPreferred: true)]
    )
    func plaintextPasswordNeedsTLS(ssl: DriverSSLConfiguration) async throws {
        let server = try FakeMySQLServer(identity: nil, asksForCleartext: true)
        defer { server.close() }
        async let sessions = server.serve(sessions: ssl.isPreferred ? 2 : 1)

        let error = await connectOutcome(port: server.port, ssl: ssl)

        #expect(error?.localizedDescription.contains(MySQLPlaintextPassword.refusalMessage) == true)
        let served = await sessions
        #expect(served.allSatisfy { $0.cleartextPassword == nil && !$0.loggedIn })
        #expect(!served.contains { $0.sawInPlaintext(Self.password) })
    }

    // Connector/C 3.4.4 reads a requested TLS as an established one for caching_sha2_password's full authentication.
    @Test("Preferred never sends the typed password to a server without TLS that asks for full SHA-2 authentication")
    func preferredKeepsPasswordFromFullSHA2Auth() async throws {
        let server = try FakeMySQLServer(identity: nil, asksForFullSHA2Auth: true)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)

        _ = await connectOutcome(port: server.port, ssl: DriverSSLConfiguration(mode: .require, isPreferred: true))

        let served = await sessions
        #expect(!served.contains { $0.sawInPlaintext(Self.password) })
        #expect(!served.contains { $0.loggedIn })
    }

    @Test("Preferred sends a password asked for in plain text over TLS, to a server that has it")
    func preferredSendsPlaintextPasswordOverTLS() async throws {
        let server = try FakeMySQLServer(identity: .rogue, asksForCleartext: true)
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = driver(port: server.port, ssl: DriverSSLConfiguration(mode: .require, isPreferred: true))

        try await driver.connect()
        try await driver.disconnect()

        let served = await session
        #expect(served.encrypted)
        #expect(served.cleartextPassword == Self.password)
        #expect(served.loggedIn)
    }

    @Test("Preferred retries in plaintext after a failed TLS handshake, as the Mac does")
    func preferredRetriesAfterBrokenHandshake() async throws {
        let server = try FakeMySQLServer(identity: nil, breaksHandshake: true)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)
        let driver = driver(port: server.port, ssl: DriverSSLConfiguration(mode: .require, isPreferred: true))

        try await driver.connect()
        try await driver.disconnect()

        let served = await sessions
        #expect(served[0].askedForTLS)
        #expect(!served[0].sawLogin)
        #expect(!served[1].askedForTLS)
        #expect(served[1].loggedIn)
    }

    @Test("Required encrypts without checking the certificate")
    func requiredAcceptsAnyCertificate() async throws {
        let server = try FakeMySQLServer(identity: .rogue)
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = driver(port: server.port, ssl: DriverSSLConfiguration(mode: .require))

        try await driver.connect()
        try await driver.disconnect()

        let served = await session
        #expect(served.encrypted)
        #expect(served.loggedIn)
    }

    @Test(
        "Behind a tunnel, Verify Identity checks the server's own name, not 127.0.0.1",
        arguments: [("localhost", true), ("db.example.com", false)]
    )
    func tunnelVerifyIdentityChecksServerName(serverName: String, connects: Bool) async throws {
        let fixtures = try CertificateFiles()
        defer { fixtures.remove() }
        let server = try FakeMySQLServer(identity: .localhost, asksForCleartext: true)
        defer { server.close() }
        async let session = server.serveOneSession()
        let ssl = DriverSSLConfiguration(mode: .verifyFull, caCertificatePath: fixtures.authority, serverName: serverName)

        let outcome = await connectOutcome(port: server.port, ssl: ssl)

        let served = await session
        #expect((outcome == nil) == connects)
        #expect(served.loggedIn == connects)
        if !connects {
            guard case .hostnameMismatch = outcome as? SSLHandshakeError else {
                Issue.record("Expected hostnameMismatch, got \(String(describing: outcome))")
                return
            }
            #expect(served.cleartextPassword == nil)
        }
    }

    @Test("Verify CA checks the chain but not the name, behind a tunnel too")
    func verifyCASkipsTheName() async throws {
        let fixtures = try CertificateFiles()
        defer { fixtures.remove() }
        let server = try FakeMySQLServer(identity: .localhost)
        defer { server.close() }
        async let session = server.serveOneSession()
        let ssl = DriverSSLConfiguration(
            mode: .verifyCa, caCertificatePath: fixtures.authority, serverName: "db.example.com"
        )

        let outcome = await connectOutcome(port: server.port, ssl: ssl)

        let served = await session
        #expect(outcome == nil)
        #expect(served.loggedIn)
    }

    @Test(
        "Behind a tunnel, a certificate no CA vouches for is refused, which Verify CA on a 127.0.0.1 dial alone would forgive",
        arguments: [TableProModels.SSLConfiguration.SSLMode.verifyCa, .verifyFull]
    )
    func tunnelRefusesUntrustedCertificate(mode: TableProModels.SSLConfiguration.SSLMode) async throws {
        let server = try FakeMySQLServer(identity: .rogue, asksForCleartext: true)
        defer { server.close() }
        async let session = server.serveOneSession()

        let outcome = await connectOutcome(
            port: server.port,
            ssl: DriverSSLConfiguration(mode: mode, serverName: "rogue")
        )

        let served = await session
        #expect(outcome != nil)
        #expect(!served.loggedIn)
        #expect(served.cleartextPassword == nil)
    }

    // A 127.0.0.1 dial with no tunnel can be a forward the user opened, which Connector/C takes for a local socket.
    @Test("Verify Identity on a direct 127.0.0.1 dial refuses a certificate the CA issued for another name")
    func directLoopbackVerifyIdentityChecksTheName() async throws {
        let fixtures = try CertificateFiles(authority: TLSTestFixtures.otherNameCACertificate)
        defer { fixtures.remove() }
        let server = try FakeMySQLServer(identity: Self.otherName, asksForCleartext: true)
        defer { server.close() }
        async let session = server.serveOneSession()

        let outcome = await connectOutcome(
            port: server.port,
            ssl: DriverSSLConfiguration(mode: .verifyFull, caCertificatePath: fixtures.authority)
        )

        let served = await session
        guard case .hostnameMismatch = outcome as? SSLHandshakeError else {
            Issue.record("Expected hostnameMismatch, got \(String(describing: outcome))")
            return
        }
        #expect(!served.loggedIn)
        #expect(served.cleartextPassword == nil)
    }

    @Test("Verify Identity on a direct 127.0.0.1 dial refuses a certificate no CA vouches for")
    func directLoopbackVerifyIdentityRefusesUntrustedCertificate() async throws {
        let server = try FakeMySQLServer(identity: .rogue, asksForCleartext: true)
        defer { server.close() }
        async let session = server.serveOneSession()

        let outcome = await connectOutcome(port: server.port, ssl: DriverSSLConfiguration(mode: .verifyFull))

        let served = await session
        #expect(outcome != nil)
        #expect(!served.loggedIn)
        #expect(served.cleartextPassword == nil)
    }

    @Test("Verify CA on a direct 127.0.0.1 dial still checks the chain only")
    func directLoopbackVerifyCASkipsTheName() async throws {
        let fixtures = try CertificateFiles(authority: TLSTestFixtures.otherNameCACertificate)
        defer { fixtures.remove() }
        let server = try FakeMySQLServer(identity: Self.otherName)
        defer { server.close() }
        async let session = server.serveOneSession()

        let outcome = await connectOutcome(
            port: server.port,
            ssl: DriverSSLConfiguration(mode: .verifyCa, caCertificatePath: fixtures.authority)
        )

        let served = await session
        #expect(outcome == nil)
        #expect(served.loggedIn)
    }

    @Test("A token session on Preferred is raised to Required, so it never falls back")
    func tokenOnPreferredIsRequired() {
        let preferred = DriverSSLConfiguration(mode: .require, isPreferred: true)
        #expect(MySQLTLSPolicy(preferred) == .preferred)
        #expect(MySQLTLSPolicy(preferred, signsInWithToken: true) == .required)
        #expect(MySQLTLSPolicy(.disabled, signsInWithToken: true) == .required)
        #expect(MySQLTLSPolicy(.disabled) == .disabled)
    }

    private func driver(port: Int, ssl: DriverSSLConfiguration) -> MySQLDriver {
        MySQLDriver(host: "127.0.0.1", port: port, user: "app", password: Self.password, database: "", ssl: ssl)
    }

    private func connectOutcome(port: Int, ssl: DriverSSLConfiguration) async -> Error? {
        let driver = driver(port: port, ssl: ssl)
        do {
            try await driver.connect()
            try await driver.disconnect()
            return nil
        } catch {
            return error
        }
    }
}

private struct CertificateFiles {
    let directory: URL
    let authority: String

    init(authority pem: String = TLSTestFixtures.caCertificate) throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("MySQLTLSPolicyTests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent("ca.pem")
        try TLSTestFixtures.data(pem).write(to: url)
        authority = url.path
    }

    func remove() {
        try? FileManager.default.removeItem(at: directory)
    }
}
