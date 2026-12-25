import Foundation
import TableProPluginKit

// Answers a server certificate for a driver whose TLS choices are "skip the check" or a `PluginServerTrust`, and sends
// the client certificate when the server asks for one. A driver that checks the server's some other way has its own
// delegate.
nonisolated final class PluginServerTrustDelegate: PluginRedirectRefusingDelegate, @unchecked Sendable {
    private let skipsVerification: Bool
    private let serverTrust: PluginServerTrust?
    private let clientCredential: URLCredential?
    private let lock = NSLock()
    private var refusal: SSLHandshakeError?

    // With neither of the first two, macOS checks the certificate as it does for any other request.
    init(skipsVerification: Bool, serverTrust: PluginServerTrust?, clientCredential: URLCredential? = nil) {
        self.skipsVerification = skipsVerification
        self.serverTrust = serverTrust
        self.clientCredential = clientCredential
    }

    // A refused certificate reaches the request only as `URLError.cancelled`; this says why, once.
    func takeRefusal() -> SSLHandshakeError? {
        lock.withLock {
            defer { refusal = nil }
            return refusal
        }
    }

    func urlSession(
        _ session: URLSession,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        switch challenge.protectionSpace.authenticationMethod {
        case NSURLAuthenticationMethodServerTrust:
            answerServerTrust(challenge.protectionSpace, completionHandler: completionHandler)
        case NSURLAuthenticationMethodClientCertificate where clientCredential != nil:
            completionHandler(.useCredential, clientCredential)
        default:
            completionHandler(.performDefaultHandling, nil)
        }
    }

    private func answerServerTrust(
        _ protectionSpace: URLProtectionSpace,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard let trust = protectionSpace.serverTrust else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        if skipsVerification {
            completionHandler(.useCredential, URLCredential(trust: trust))
            return
        }
        guard let serverTrust else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        if let refused = serverTrust.refusal(of: trust, host: protectionSpace.host) {
            lock.withLock { refusal = refused }
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        completionHandler(.useCredential, URLCredential(trust: trust))
    }
}
