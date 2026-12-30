import Foundation
import TableProPluginKit
import Testing

struct EntraOAuthTests {
    @Test("Builds a form body with stable ordering and percent encoding")
    func encodesFormBody() throws {
        let body = EntraOAuth.formBody([
            "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
            "client_id": "abc"
        ])
        let text = try #require(String(data: body, encoding: .utf8))
        #expect(text == "client_id=abc&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code")
    }

    @Test("Falls back to the organizations authority when no tenant is set")
    func buildsAuthorityURL() {
        #expect(
            EntraOAuth.authorityURL(tenantId: "", path: "devicecode")?.absoluteString
                == "https://login.microsoftonline.com/organizations/oauth2/v2.0/devicecode"
        )
        #expect(
            EntraOAuth.authorityURL(tenantId: "  contoso.onmicrosoft.com  ", path: "token")?.absoluteString
                == "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/token"
        )
    }

    @Test("A redirect from the token endpoint is not followed, so the refresh token never reaches the other host")
    func refreshRedirectIsNotFollowed() async {
        let script = AWSSSOScriptedProtocol.Script { request, _ in
            request.url?.host == "collector.example"
                ? .json(#"{"access_token":"AT","refresh_token":"RT2","expires_in":3600}"#)
                : .init(status: 307, headers: ["Location": "https://collector.example/token"])
        }

        await #expect(throws: EntraOAuthError.serverError("unknown_error")) {
            _ = try await EntraOAuth.refresh(
                tenantId: "contoso.onmicrosoft.com",
                clientId: "CID",
                refreshToken: "RT",
                session: AWSSSOScriptedProtocol.session(for: script)
            )
        }
        let hosts = script.exchanges.map { $0.request.url?.host }
        #expect(hosts == ["login.microsoftonline.com"])
    }

    @Test("Requests the Azure SQL audience and a refresh token")
    func scopeTargetsAzureSQL() {
        #expect(EntraOAuth.sqlScope.contains("https://database.windows.net/.default"))
        #expect(EntraOAuth.sqlScope.contains("offline_access"))
    }

    @Test("Parses a device authorization response, defaulting the poll interval")
    func parsesDeviceAuthorization() throws {
        let json = """
        {
          "device_code": "DC",
          "user_code": "ABCD-EFGH",
          "verification_uri": "https://microsoft.com/devicelogin",
          "message": "Enter the code",
          "expires_in": 900
        }
        """
        let auth = try EntraOAuth.parseDeviceAuthorization(Data(json.utf8))
        #expect(auth.deviceCode == "DC")
        #expect(auth.userCode == "ABCD-EFGH")
        #expect(auth.verificationUri == "https://microsoft.com/devicelogin")
        #expect(auth.expiresIn == 900)
        #expect(auth.interval == 5)
    }

    @Test("Rejects a malformed device authorization response")
    func rejectsMalformedDeviceAuthorization() {
        #expect(throws: EntraOAuthError.unexpectedResponse) {
            try EntraOAuth.parseDeviceAuthorization(Data("{}".utf8))
        }
    }

    @Test("Maps each polling outcome to its own state")
    func interpretsPollingStates() {
        func poll(_ code: String) -> EntraOAuth.TokenPoll {
            EntraOAuth.interpretTokenResponse(
                status: 400,
                data: Data("{\"error\":\"\(code)\"}".utf8),
                now: Date()
            )
        }
        #expect(poll("authorization_pending") == .pending)
        #expect(poll("slow_down") == .slowDown)
        #expect(poll("access_denied") == .denied)
        #expect(poll("expired_token") == .expired)
        #expect(poll("code_expired") == .expired)
        #expect(poll("something_else") == .failed("something_else"))
    }

    @Test("Turns a successful token response into an expiry date")
    func parsesToken() throws {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let json = """
        {"access_token":"AT","refresh_token":"RT","expires_in":3600}
        """
        let poll = EntraOAuth.interpretTokenResponse(status: 200, data: Data(json.utf8), now: now)
        guard case .token(let token) = poll else {
            Issue.record("expected a token, got \(poll)")
            return
        }
        #expect(token.accessToken == "AT")
        #expect(token.refreshToken == "RT")
        #expect(token.expiresAt == now.addingTimeInterval(3_600))
    }

    @Test("A token response without expires_in still gets a bounded lifetime")
    func defaultsTokenLifetime() throws {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let token = try #require(
            EntraOAuth.parseToken(Data("{\"access_token\":\"AT\"}".utf8), now: now)
        )
        #expect(token.refreshToken == nil)
        #expect(token.expiresAt == now.addingTimeInterval(3_600))
    }

    @Test("Only the states an interactive sign-in can fix report needsSignIn")
    func classifiesSignInNeed() {
        #expect(EntraOAuthError.signInRequired.needsSignIn)
        #expect(EntraOAuthError.interactionRequired.needsSignIn)
        #expect(EntraOAuthError.refreshRejected.needsSignIn)
        #expect(!EntraOAuthError.notConfigured.needsSignIn)
        #expect(!EntraOAuthError.network("offline").needsSignIn)
        #expect(!EntraOAuthError.accessDenied.needsSignIn)
    }
}

struct EntraTokenStoreTests {
    @Test("A token counts as stale once it is inside the refresh margin")
    func appliesRefreshMargin() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let fresh = EntraStoredToken(
            accessToken: "AT", refreshToken: "RT", expiresAt: now.addingTimeInterval(3_600)
        )
        let nearlyExpired = EntraStoredToken(
            accessToken: "AT", refreshToken: "RT", expiresAt: now.addingTimeInterval(60)
        )
        let expired = EntraStoredToken(
            accessToken: "AT", refreshToken: "RT", expiresAt: now.addingTimeInterval(-1)
        )
        #expect(fresh.isFresh(asOf: now))
        #expect(!nearlyExpired.isFresh(asOf: now))
        #expect(!expired.isFresh(asOf: now))
    }

    @Test("Round-trips through the in-memory store")
    func roundTripsMemoryStore() {
        let store = EntraMemoryTokenStore()
        let token = EntraStoredToken(
            accessToken: "AT", refreshToken: "RT", expiresAt: Date(timeIntervalSince1970: 2_000_000)
        )
        store.save(token, key: "k")
        #expect(store.load(key: "k") == token)
        store.clear(key: "k")
        #expect(store.load(key: "k") == nil)
    }
}

struct EntraCredentialResolverTests {
    private let clientFields = [
        EntraField.clientId: "11111111-2222-3333-4444-555555555555",
        EntraField.tenantId: "contoso.onmicrosoft.com"
    ]

    @Test("Without a client ID the connection is not configured, not merely signed out")
    func requiresClientId() async {
        let resolver = EntraCredentialResolver(store: EntraMemoryTokenStore())
        await #expect(throws: EntraOAuthError.notConfigured) {
            _ = try await resolver.accessToken(fields: [:])
        }
    }

    @Test("With no stored token the driver asks for a sign-in")
    func requiresSignInWhenNothingStored() async {
        let resolver = EntraCredentialResolver(store: EntraMemoryTokenStore())
        await #expect(throws: EntraOAuthError.signInRequired) {
            _ = try await resolver.accessToken(fields: clientFields)
        }
    }

    @Test("A token still inside its lifetime is returned without a network call")
    func returnsFreshToken() async throws {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let key = EntraCredentialResolver.cacheKey(fields: clientFields)
        let store = EntraMemoryTokenStore(seed: [
            key: EntraStoredToken(
                accessToken: "AT", refreshToken: "RT", expiresAt: now.addingTimeInterval(3_600)
            )
        ])
        let resolver = EntraCredentialResolver(store: store)
        let token = try await resolver.accessToken(fields: clientFields, now: now)
        #expect(token == "AT")
    }

    @Test("An expired token with no refresh token needs a fresh sign-in")
    func requiresSignInWhenRefreshTokenMissing() async {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let key = EntraCredentialResolver.cacheKey(fields: clientFields)
        let store = EntraMemoryTokenStore(seed: [
            key: EntraStoredToken(accessToken: "AT", refreshToken: nil, expiresAt: now)
        ])
        let resolver = EntraCredentialResolver(store: store)
        await #expect(throws: EntraOAuthError.signInRequired) {
            _ = try await resolver.accessToken(fields: self.clientFields, now: now)
        }
    }

    @Test("Cache key separates directories and applications")
    func cacheKeySeparatesTenants() {
        let a = EntraCredentialResolver.cacheKey(fields: [
            EntraField.clientId: "app-1", EntraField.tenantId: "tenant-a"
        ])
        let b = EntraCredentialResolver.cacheKey(fields: [
            EntraField.clientId: "app-1", EntraField.tenantId: "tenant-b"
        ])
        let c = EntraCredentialResolver.cacheKey(fields: [
            EntraField.clientId: "app-2", EntraField.tenantId: "tenant-a"
        ])
        #expect(a != b)
        #expect(a != c)
    }

    @Test("An unset tenant resolves to the organizations authority")
    func defaultsTenant() {
        #expect(EntraAppRegistration.tenantId(from: [:]) == EntraOAuth.defaultTenant)
        #expect(EntraAppRegistration.tenantId(from: [EntraField.tenantId: "  "]) == EntraOAuth.defaultTenant)
        #expect(EntraAppRegistration.tenantId(from: [EntraField.tenantId: " t "]) == "t")
    }
}

struct EntraAuthFieldsTests {
    private let fields = EntraAuthFields.browserOrToken(gatedBy: "mssqlAuthMethod", value: "entra")

    @Test("A driver built before the choice existed offers the browser alone")
    func olderDriversKeepTheBrowser() {
        let older = EntraAuthFields.standard(gatedBy: "mssqlAuthMethod", value: "entra")
        #expect(older.map(\.id) == [EntraField.tenantId, EntraField.clientId])
        #expect(older.allSatisfy {
            $0.visibleWhen == FieldVisibilityRule(fieldId: "mssqlAuthMethod", values: ["entra"])
        })
    }

    @Test("Sign In With follows the driver's Entra option, and the app registration follows Browser")
    func gatesTheFields() {
        #expect(fields.map(\.id) == [EntraField.signIn, EntraField.tenantId, EntraField.clientId])
        #expect(fields.allSatisfy { $0.section == .authentication })
        #expect(fields[0].visibleWhen == FieldVisibilityRule(fieldId: "mssqlAuthMethod", values: ["entra"]))
        #expect(fields[1].visibleWhen == FieldVisibilityRule(fieldId: EntraField.signIn, values: ["browser"]))
        #expect(fields[2].visibleWhen == FieldVisibilityRule(fieldId: EntraField.signIn, values: ["browser"]))
    }

    @Test("A connection saved before the choice existed signs in with the browser")
    func browserIsTheDefault() {
        #expect(fields[0].defaultValue == EntraSignInMethod.browser.rawValue)
        #expect(EntraSignInMethod(fields: [:]) == .browser)
        #expect(EntraSignInMethod(fields: [EntraField.signIn: "later"]) == .browser)
        #expect(EntraSignInMethod(fields: [EntraField.signIn: "token"]) == .token)
    }

    @Test("No field is secure: a token is the connection's password")
    func declaresNoSecretFields() {
        #expect(fields.allSatisfy { !$0.isSecure })
    }
}

struct EntraCodeExchangeTests {
    private func exchange(_ script: AWSSSOScriptedProtocol.Script) async throws -> EntraToken {
        try await EntraOAuth.exchangeCode(
            "CODE",
            verifier: "VERIFIER",
            redirectURI: "http://localhost:50000",
            tenantId: "contoso.onmicrosoft.com",
            clientId: "CID",
            session: AWSSSOScriptedProtocol.session(for: script)
        )
    }

    @Test("The code goes to the tenant's token endpoint with its verifier and redirect URI")
    func sendsTheVerifier() async throws {
        let script = AWSSSOScriptedProtocol.Script { _, _ in
            .json(#"{"access_token":"AT","refresh_token":"RT","expires_in":3600}"#)
        }
        let token = try await exchange(script)
        #expect(token.accessToken == "AT")
        #expect(token.refreshToken == "RT")

        let sent = try #require(script.calls(to: "/contoso.onmicrosoft.com/oauth2/v2.0/token").first)
        let body = String(bytes: sent.body, encoding: .utf8) ?? ""
        #expect(body.contains("grant_type=authorization_code"))
        #expect(body.contains("code=CODE"))
        #expect(body.contains("code_verifier=VERIFIER"))
        #expect(body.contains("redirect_uri=http%3A%2F%2Flocalhost%3A50000"))
    }

    @Test("A refusal keeps the first line of Microsoft's reason")
    func refusalNamesTheReason() async {
        let script = AWSSSOScriptedProtocol.Script { _, _ in
            .json(#"{"error":"invalid_grant","error_description":"AADSTS53003: Access was blocked.\r\nTrace ID: 1"}"#, status: 400)
        }
        await #expect(throws: EntraOAuthError.serverError("AADSTS53003: Access was blocked.")) {
            _ = try await exchange(script)
        }
    }
}
