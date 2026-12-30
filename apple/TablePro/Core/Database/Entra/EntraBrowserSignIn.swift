import Foundation
import os
import TableProHTTP
import TableProPluginKit

enum EntraBrowserSignInError: LocalizedError, Equatable {
    case listenerUnavailable
    case browserDidNotOpen
    case timedOut

    var errorDescription: String? {
        switch self {
        case .listenerUnavailable:
            return String(localized: "TablePro could not listen for the browser's answer. Try again.")
        case .browserDidNotOpen:
            return String(localized: "TablePro could not open your browser.")
        case .timedOut:
            return String(localized: "The browser sign-in timed out.")
        }
    }
}

// Authorization code with PKCE in the user's own browser (RFC 8252), which a policy against device codes doesn't block.
struct EntraBrowserSignIn: Sendable {
    typealias OpenURL = @Sendable (URL) async -> Bool

    // The registered redirect URI is http://localhost. Entra ID matches it on any port, and only for that name.
    private static let redirectHost = "http://localhost"
    private static let callbackPath = "/"
    private static let logger = Logger(subsystem: "com.TablePro", category: "EntraBrowserSignIn")

    let tenantId: String
    let clientId: String
    var session: URLSession = .shared
    var timeout: TimeInterval = 300

    func run(openURL: @escaping OpenURL) async throws -> EntraToken {
        let pkce = OAuthPKCE()
        let listener = Self.listener(expectedState: pkce.state)
        defer { listener.stop() }

        let port: UInt16
        do {
            port = try await listener.start()
        } catch is LoopbackRedirectListenerError {
            throw EntraBrowserSignInError.listenerUnavailable
        }
        let redirectURI = "\(Self.redirectHost):\(port)"
        guard let url = authorizationURL(pkce: pkce, redirectURI: redirectURI) else {
            throw EntraOAuthError.unexpectedResponse
        }
        try Task.checkCancellation()
        guard await openURL(url) else { throw EntraBrowserSignInError.browserDidNotOpen }

        let code = try await listener.outcome(timeout: timeout, timeoutError: EntraBrowserSignInError.timedOut)
        return try await EntraOAuth.exchangeCode(
            code,
            verifier: pkce.verifier,
            redirectURI: redirectURI,
            tenantId: tenantId,
            clientId: clientId,
            session: session
        )
    }

    func authorizationURL(pkce: OAuthPKCE, redirectURI: String) -> URL? {
        guard let endpoint = EntraOAuth.authorityURL(tenantId: tenantId, path: "authorize"),
              var components = URLComponents(url: endpoint, resolvingAgainstBaseURL: false)
        else { return nil }
        let query = EntraOAuth.formBody([
            "client_id": clientId,
            "response_type": "code",
            "redirect_uri": redirectURI,
            "scope": EntraOAuth.sqlScope,
            "code_challenge": pkce.challenge,
            "code_challenge_method": "S256",
            "state": pkce.state,
            "prompt": "select_account"
        ])
        components.percentEncodedQuery = String(bytes: query, encoding: .utf8)
        return components.url
    }

    private static func listener(expectedState: String) -> LoopbackRedirectListener<String> {
        LoopbackRedirectListener(port: 0) { head in
            let text = LoopbackRedirectRequest.text(of: head)
            switch OAuthLoopbackCallback.parse(requestHead: text, path: callbackPath, expectedState: expectedState) {
            case .ignore:
                return .ignore(LoopbackRedirectPage.badRequest)
            case .code(let code):
                return .settle(successPage, .success(code))
            case .denied(let error, let description):
                logger.info("The Entra ID redirect carried an OAuth error: \(error, privacy: .private)")
                let failure: EntraOAuthError = error == "access_denied" ? .accessDenied : .serverError(description ?? error)
                return .settle(failurePage, .failure(failure))
            }
        }
    }

    private static let successPage = LoopbackRedirectPage.response(
        status: "200 OK",
        title: "TablePro",
        message: String(localized: "Signed in to Microsoft Entra ID. You can close this window and return to TablePro.")
    )

    private static let failurePage = LoopbackRedirectPage.response(
        status: "200 OK",
        title: "TablePro",
        message: String(localized: "The sign-in did not finish. Close this window and try again in TablePro.")
    )
}
