import Foundation
import TableProPluginKit

// Answers a server certificate for a driver whose TLS choices are "skip the check" or a `PluginServerTrust`. A driver
// that presents a client certificate, or checks the server's some other way, has its own delegate.
nonisolated final class PluginServerTrustDelegate: PluginRedirectRefusingDelegate, @unchecked Sendable {
    private let skipsVerification: Bool
    private let serverTrust: PluginServerTrust?
    private let lock = NSLock()
    private var refusal: SSLHandshakeError?

    // With neither, macOS checks the certificate as it does for any other request.
    init(skipsVerification: Bool, serverTrust: PluginServerTrust?) {
        self.skipsVerification = skipsVerification
        self.serverTrust = serverTrust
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
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = challenge.protectionSpace.serverTrust
        else {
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
        if let refused = serverTrust.refusal(of: trust, host: challenge.protectionSpace.host) {
            lock.withLock { refusal = refused }
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        completionHandler(.useCredential, URLCredential(trust: trust))
    }
}
