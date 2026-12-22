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
