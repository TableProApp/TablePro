import AppKit
import Foundation
import TableProHTTP
import TableProPluginKit

enum EntraSignInService {
    static func needsSignIn(_ error: Error) -> Bool {
        guard let entraError = error as? EntraOAuthError else { return false }
        return entraError.needsSignIn
    }

    // The browser flow needs a redirect URI on the app registration. One without it signs in with a code instead.
    @MainActor
    static func signIn(fields: [String: String], window: NSWindow?) async throws {
        let clientId = EntraAppRegistration.clientId(from: fields)
        guard !clientId.isEmpty else { throw EntraOAuthError.notConfigured }
        let browser = EntraBrowserSignIn(tenantId: EntraAppRegistration.tenantId(from: fields), clientId: clientId)

        let presenter = EntraSignInPresenter()
        defer { presenter.close() }
        presenter.show(parent: window)

        let token: EntraToken
        do {
            token = try await presenter.untilStopped {
                try await browser.run { url in await presenter.openBrowser(url) }
            }
        } catch where presenter.wantsCode {
            token = try await presenter.untilStopped {
                try await EntraOAuth.signIn(
                    tenantId: EntraAppRegistration.tenantId(from: fields),
                    clientId: clientId,
                    openVerificationURL: { url, code in
                        Task { @MainActor in presenter.showCode(code, url: url) }
                    }
                )
            }
        }
        // Only here, so a token that arrives after Cancel is never kept.
        EntraKeychainTokenStore.shared.save(
            EntraStoredToken(token),
            key: EntraCredentialResolver.cacheKey(fields: fields)
        )
    }

    static func signOut(fields: [String: String]) async {
        await EntraCredentialResolver.shared.signOut(fields: fields)
    }
}
