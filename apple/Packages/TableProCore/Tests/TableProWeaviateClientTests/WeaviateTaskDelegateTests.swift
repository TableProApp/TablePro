import Foundation
@testable import TableProWeaviateClient
import Testing

private final class IgnoringChallengeSender: NSObject, URLAuthenticationChallengeSender {
    func use(_ credential: URLCredential, for challenge: URLAuthenticationChallenge) {}
    func continueWithoutCredential(for challenge: URLAuthenticationChallenge) {}
    func cancel(_ challenge: URLAuthenticationChallenge) {}
}

struct WeaviateTaskDelegateTests {
    private func answer(
        method: String,
        clientCredential: URLCredential?
    ) -> (disposition: URLSession.AuthChallengeDisposition, credential: URLCredential?) {
        let delegate = WeaviateTaskDelegate(
            transport: nil,
            serverTrustCheck: { _, _ in nil },
            clientCredential: clientCredential
        )
        let challenge = URLAuthenticationChallenge(
            protectionSpace: URLProtectionSpace(
                host: "weaviate.example.com",
                port: 443,
                protocol: NSURLProtectionSpaceHTTPS,
                realm: nil,
                authenticationMethod: method
            ),
            proposedCredential: nil,
            previousFailureCount: 0,
            failureResponse: nil,
            error: nil,
            sender: IgnoringChallengeSender()
        )
        let session = URLSession(configuration: .ephemeral)
        defer { session.invalidateAndCancel() }
        var answer: (URLSession.AuthChallengeDisposition, URLCredential?) = (.rejectProtectionSpace, nil)
        let task = session.dataTask(with: URLRequest(url: URL(fileURLWithPath: "/")))
        delegate.urlSession(session, task: task, didReceive: challenge) { answer = ($0, $1) }
        return answer
    }

    @Test("The client certificate answers a server that asks for one, and nothing else")
    func sendsTheClientCertificate() throws {
        let credential = URLCredential(user: "stands in for an identity", password: "", persistence: .none)

        let asked = answer(method: NSURLAuthenticationMethodClientCertificate, clientCredential: credential)
        #expect(asked.disposition == .useCredential)
        #expect(asked.credential === credential)
        #expect(answer(method: NSURLAuthenticationMethodHTTPBasic, clientCredential: credential).disposition
            == .performDefaultHandling)
    }

    @Test("Without a client certificate, the request is left to macOS")
    func leavesTheRequestWithoutOne() {
        let asked = answer(method: NSURLAuthenticationMethodClientCertificate, clientCredential: nil)
        #expect(asked.disposition == .performDefaultHandling)
        #expect(asked.credential == nil)
    }
}
