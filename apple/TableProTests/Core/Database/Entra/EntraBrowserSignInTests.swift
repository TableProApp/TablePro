import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct EntraBrowserSignInTests {
    private static let signIn = EntraBrowserSignIn(
        tenantId: "contoso.onmicrosoft.com",
        clientId: "11111111-2222-3333-4444-555555555555",
        session: EntraTokenEndpointProtocol.session,
        timeout: 20
    )

    private static func parameters(of url: URL) -> [String: String] {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        return Dictionary(items.map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
    }

    // Plays the browser: goes back to the redirect URI the page was given, with the query Microsoft would add.
    private static func answer(_ page: URL, query: @escaping @Sendable (_ state: String) -> String) {
        let sent = parameters(of: page)
        guard let redirect = sent["redirect_uri"]?.replacingOccurrences(of: "localhost", with: "127.0.0.1"),
              let url = URL(string: "\(redirect)/?\(query(sent["state"] ?? ""))")
        else { return }
        Task { _ = try? await URLSession(configuration: .ephemeral).data(from: url) }
    }

    @Test("The sign-in page is asked for a code, bound to this sign-in by PKCE and state")
    func authorizationURL() throws {
        let pkce = OAuthPKCE()
        let url = try #require(Self.signIn.authorizationURL(pkce: pkce, redirectURI: "http://localhost:50000"))
        #expect(url.scheme == "https")
        #expect(url.host == "login.microsoftonline.com")
        #expect(url.path == "/contoso.onmicrosoft.com/oauth2/v2.0/authorize")

        let sent = Self.parameters(of: url)
        #expect(sent["client_id"] == "11111111-2222-3333-4444-555555555555")
        #expect(sent["response_type"] == "code")
        #expect(sent["redirect_uri"] == "http://localhost:50000")
        #expect(sent["scope"] == EntraOAuth.sqlScope)
        #expect(sent["code_challenge"] == pkce.challenge)
        #expect(sent["code_challenge_method"] == "S256")
        #expect(sent["state"] == pkce.state)
        #expect(!url.absoluteString.contains(pkce.verifier))
    }

    @Test("The code the browser brings back becomes a token")
    func completesTheSignIn() async throws {
        let token = try await Self.signIn.run { page in
            Self.answer(page) { "code=CODE&state=\($0)" }
            return true
        }
        #expect(token.accessToken == "ACCESS")
        #expect(token.refreshToken == "REFRESH")
    }

    @Test("A denial in the browser ends the sign-in")
    func denialEndsTheSignIn() async {
        await #expect(throws: EntraOAuthError.accessDenied) {
            _ = try await Self.signIn.run { page in
                Self.answer(page) { "error=access_denied&state=\($0)" }
                return true
            }
        }
    }

    @Test("Microsoft's reason reaches the user")
    func refusalKeepsTheReason() async {
        await #expect(throws: EntraOAuthError.serverError("AADSTS65004: Declined")) {
            _ = try await Self.signIn.run { page in
                Self.answer(page) { "error=consent_required&error_description=AADSTS65004:+Declined&state=\($0)" }
                return true
            }
        }
    }

    @Test("A browser that doesn't open fails at once")
    func browserDoesNotOpen() async {
        await #expect(throws: EntraBrowserSignInError.browserDidNotOpen) {
            _ = try await Self.signIn.run { _ in false }
        }
    }

    @Test("Cancelling ends the wait for the browser")
    func cancellingEndsTheWait() async {
        let opened = AsyncStream<Void>.makeStream()
        let run = Task {
            try await Self.signIn.run { _ in
                opened.continuation.yield()
                return true
            }
        }
        for await _ in opened.stream { break }
        run.cancel()
        await #expect(throws: CancellationError.self) { _ = try await run.value }
    }
}

@MainActor
struct EntraSignInPresenterTests {
    // Returns once the work is running, so that stopping it is never lost before it starts.
    private func start(
        _ presenter: EntraSignInPresenter,
        _ work: @escaping @Sendable () async throws -> String
    ) async -> Task<String, any Error> {
        let started = AsyncStream<Void>.makeStream()
        let run = Task {
            try await presenter.untilStopped {
                started.continuation.yield()
                return try await work()
            }
        }
        for await _ in started.stream { break }
        return run
    }

    private static let waits: @Sendable () async throws -> String = {
        try await Task.sleep(for: .seconds(60))
        return "TOKEN"
    }

    @Test("Use a Code Instead ends the browser wait and asks for a code")
    func switchesToACode() async {
        let presenter = EntraSignInPresenter()
        let run = await start(presenter, Self.waits)
        presenter.useCode()
        await #expect(throws: CancellationError.self) { _ = try await run.value }
        #expect(presenter.wantsCode)
        #expect(presenter.step == .requestingCode)
        #expect(presenter.page == nil)
    }

    @Test("Cancel ends the sign-in without asking for a code")
    func cancelEndsTheSignIn() async {
        let presenter = EntraSignInPresenter()
        let run = await start(presenter, Self.waits)
        presenter.cancel()
        await #expect(throws: CancellationError.self) { _ = try await run.value }
        #expect(!presenter.wantsCode)
    }

    @Test("A token that arrives although the sign-in was stopped is dropped")
    func lateAnswerIsDropped() async {
        let presenter = EntraSignInPresenter()
        // Ignores its cancellation, as an exchange that already has its answer does.
        let run = await start(presenter) {
            try? await Task.sleep(for: .seconds(60))
            return "TOKEN"
        }
        presenter.cancel()
        await #expect(throws: CancellationError.self) { _ = try await run.value }
    }
}

private final class EntraTokenEndpointProtocol: URLProtocol, @unchecked Sendable {
    static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [EntraTokenEndpointProtocol.self]
        return URLSession(configuration: configuration)
    }()

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url,
              let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)
        else { return }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(#"{"access_token":"ACCESS","refresh_token":"REFRESH","expires_in":3600}"#.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}
