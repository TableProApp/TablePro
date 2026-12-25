import Foundation
import Security
import TableProPluginKit
import TableProTLSTestFixtures
import Testing

struct PluginServerTrustDelegateTests {
    private final class IgnoringChallengeSender: NSObject, URLAuthenticationChallengeSender {
        func use(_ credential: URLCredential, for challenge: URLAuthenticationChallenge) {}
        func continueWithoutCredential(for challenge: URLAuthenticationChallenge) {}
        func cancel(_ challenge: URLAuthenticationChallenge) {}
    }

    private final class ProtectionSpace: URLProtectionSpace, @unchecked Sendable {
        private let trust: SecTrust?

        init(host: String, method: String, trust: SecTrust?) {
            self.trust = trust
            super.init(host: host, port: 443, protocol: NSURLProtectionSpaceHTTPS, realm: nil, authenticationMethod: method)
        }

        required init?(coder: NSCoder) {
            nil
        }

        override var serverTrust: SecTrust? { trust }
    }

    private func answer(
        _ delegate: PluginServerTrustDelegate,
        host: String = "127.0.0.1",
        method: String = NSURLAuthenticationMethodServerTrust,
        trust: SecTrust?
    ) -> (disposition: URLSession.AuthChallengeDisposition, credential: URLCredential?) {
        let challenge = URLAuthenticationChallenge(
            protectionSpace: ProtectionSpace(host: host, method: method, trust: trust),
            proposedCredential: nil,
            previousFailureCount: 0,
            failureResponse: nil,
            error: nil,
            sender: IgnoringChallengeSender()
        )
        var answer: (URLSession.AuthChallengeDisposition, URLCredential?) = (.rejectProtectionSpace, nil)
        delegate.urlSession(URLSession.shared, didReceive: challenge) { answer = ($0, $1) }
        return answer
    }

    private func serverTrust(_ mode: SSLMode, serverName: String? = nil) throws -> PluginServerTrust? {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("ca-\(UUID().uuidString).pem")
        try TLSTestFixtures.data(TLSTestFixtures.serverNameCACertificate).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        return try PluginServerTrust.make(
            for: SSLConfiguration(mode: mode, caCertificatePath: file.path),
            serverName: serverName
        )
    }

    private func trust(_ leaf: String) throws -> SecTrust {
        try #require(TLSTestFixtures.serverTrust(leaf: leaf))
    }

    @Test("Skipping the check accepts any certificate, even beside a trust check")
    func skipsVerification() throws {
        for serverTrust in [nil, try serverTrust(.verifyIdentity)] {
            let delegate = PluginServerTrustDelegate(skipsVerification: true, serverTrust: serverTrust)
            let answered = answer(delegate, host: "other.example.com", trust: try trust(TLSTestFixtures.databaseServerCertificate))

            #expect(answered.disposition == .useCredential)
            #expect(answered.credential != nil)
            #expect(delegate.takeRefusal() == nil)
        }
    }

    @Test("With no check of its own, the certificate is left to macOS")
    func leavesTheCheckToTheSystem() throws {
        let delegate = PluginServerTrustDelegate(skipsVerification: false, serverTrust: nil)
        let answered = answer(delegate, trust: try trust(TLSTestFixtures.databaseServerCertificate))

        #expect(answered.disposition == .performDefaultHandling)
        #expect(answered.credential == nil)
    }

    @Test("A certificate the check accepts is used")
    func acceptsATrustedCertificate() throws {
        let delegate = PluginServerTrustDelegate(
            skipsVerification: false,
            serverTrust: try serverTrust(.verifyIdentity, serverName: "db.example.com")
        )
        let answered = answer(delegate, trust: try trust(TLSTestFixtures.databaseServerCertificate))

        #expect(answered.disposition == .useCredential)
        #expect(delegate.takeRefusal() == nil)
    }

    @Test("A certificate the check refuses ends the request, and the reason is handed over once")
    func refusesAndSaysWhy() throws {
        let delegate = PluginServerTrustDelegate(
            skipsVerification: false,
            serverTrust: try serverTrust(.verifyIdentity, serverName: "db.example.com")
        )
        let answered = answer(delegate, trust: try trust(TLSTestFixtures.loopbackServerCertificate))

        #expect(answered.disposition == .cancelAuthenticationChallenge)
        #expect(answered.credential == nil)
        guard case .hostnameMismatch = delegate.takeRefusal() else {
            Issue.record("expected a host name mismatch")
            return
        }
        #expect(delegate.takeRefusal() == nil)
    }

    private func withFiles<Result>(_ pems: [String], _ body: ([String]) throws -> Result) throws -> Result {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tls-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let paths = try pems.enumerated().map { index, pem in
            let file = folder.appendingPathComponent("\(index).pem")
            try TLSTestFixtures.data(pem).write(to: file)
            return file.path
        }
        return try body(paths)
    }

    @Test("The CA file from the SSL settings is the only authority, and the certificate has to name the server")
    func checksAgainstTheChosenCA() throws {
        try withFiles([TLSTestFixtures.serverNameCACertificate, TLSTestFixtures.caCertificate]) { paths in
            func disposition(_ mode: SSLMode, ca: String, serverName: String) throws -> URLSession.AuthChallengeDisposition {
                let delegate = try PluginServerTrustDelegate(
                    ssl: SSLConfiguration(mode: mode, caCertificatePath: ca),
                    skipsVerification: false,
                    serverName: serverName
                )
                return answer(delegate, trust: try trust(TLSTestFixtures.databaseServerCertificate)).disposition
            }
            let named = try disposition(.verifyIdentity, ca: paths[0], serverName: "db.example.com")
            let unnamed = try disposition(.verifyCa, ca: paths[0], serverName: "other.example.com")
            let misnamed = try disposition(.verifyIdentity, ca: paths[0], serverName: "other.example.com")
            let otherCA = try disposition(.verifyCa, ca: paths[1], serverName: "db.example.com")

            #expect(named == .useCredential)
            #expect(unnamed == .useCredential)
            #expect(misnamed == .cancelAuthenticationChallenge)
            #expect(otherCA == .cancelAuthenticationChallenge)
        }
    }

    @Test("Verify CA without a CA file is refused, unless the driver's own toggle skips the check")
    func verifyCANeedsItsFile() throws {
        let ssl = SSLConfiguration(mode: .verifyCa)

        #expect(throws: PluginServerTrustError.verifyCANeedsCertificate) {
            try PluginServerTrustDelegate(ssl: ssl, skipsVerification: false, serverName: nil)
        }
        #expect(throws: Never.self) {
            try PluginServerTrustDelegate(ssl: ssl, skipsVerification: true, serverName: nil)
        }
    }

    @Test("The client certificate is sent when the server asks, in every mode that encrypts", arguments: SSLMode.allCases)
    func sendsTheClientCertificate(mode: SSLMode) throws {
        let files = [
            TLSTestFixtures.serverNameCACertificate, TLSTestFixtures.clientCertificate, TLSTestFixtures.clientKeyPKCS8
        ]
        let delegate = try withFiles(files) { paths in
            try PluginServerTrustDelegate(
                ssl: SSLConfiguration(
                    mode: mode,
                    caCertificatePath: paths[0],
                    clientCertificatePath: paths[1],
                    clientKeyPath: paths[2]
                ),
                skipsVerification: false,
                serverName: nil
            )
        }
        let answered = answer(delegate, method: NSURLAuthenticationMethodClientCertificate, trust: nil)

        #expect(answered.disposition == (mode == .disabled ? .performDefaultHandling : .useCredential))
        #expect((answered.credential?.identity != nil) == (mode != .disabled))
    }

    @Test("A client certificate without its key, or with one that is not a key, is refused before any request")
    func refusesAnUnusableClientCertificate() throws {
        try withFiles([TLSTestFixtures.clientCertificate]) { paths in
            func refusal(key: String) -> String? {
                do {
                    _ = try PluginClientCertificate.credential(
                        for: SSLConfiguration(mode: .required, clientCertificatePath: paths[0], clientKeyPath: key)
                    )
                    return nil
                } catch {
                    return error.localizedDescription
                }
            }
            #expect(refusal(key: " ") == PluginClientCertificateError.needsKey.message)
            #expect(refusal(key: paths[0])?.contains(paths[0]) == true)
        }
    }

    @Test("A challenge for anything but the server's certificate gets no answer of its own", arguments: [
        NSURLAuthenticationMethodClientCertificate, NSURLAuthenticationMethodHTTPBasic
    ])
    func leavesOtherChallengesAlone(method: String) {
        let delegate = PluginServerTrustDelegate(skipsVerification: true, serverTrust: nil)

        #expect(answer(delegate, method: method, trust: nil).disposition == .performDefaultHandling)
    }

    @Test("A redirect is refused, so credential headers stay with the server they were meant for")
    func refusesRedirects() async throws {
        let elsewhere = ClickHouseStubServer()
        let target = "http://\(elsewhere.host):8123/"
        let server = ClickHouseStubServer { _ in
            ClickHouseStubReply(statusCode: 307, body: "", headers: ["Location": target])
        }
        let session = URLSession(
            configuration: ClickHouseStubServer.stubConfiguration(),
            delegate: PluginServerTrustDelegate(skipsVerification: true, serverTrust: nil),
            delegateQueue: nil
        )
        defer { session.invalidateAndCancel() }

        let (_, response) = try await session.data(from: try #require(URL(string: "http://\(server.host):9200/")))

        #expect((response as? HTTPURLResponse)?.statusCode == 307)
        #expect(elsewhere.requests.isEmpty)
    }
}
