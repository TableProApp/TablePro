import AppKit
import Foundation
import TableProHTTP
import TableProPluginKit

enum EntraSignInService {
    /// True when the driver failed only because nobody has signed in yet, or the saved sign-in
    /// can no longer be refreshed. The connection form offers the browser flow on these.
    static func needsSignIn(_ error: Error) -> Bool {
        guard let entraError = error as? EntraOAuthError else { return false }
        return entraError.needsSignIn
    }

    // The code shows in a sheet until the sign-in finishes; Cancel there ends the wait.
    @MainActor
    static func signIn(fields: [String: String], window: NSWindow?) async throws {
        let presenter = EntraDeviceCodePresenter()
        defer { presenter.close() }
        let work = Task { @MainActor in
            try await EntraCredentialResolver.shared.signIn(
                fields: fields,
                presentCode: { url, userCode in
                    Task { @MainActor in presenter.show(url: url, code: userCode, parent: window) }
                }
            )
        }
        presenter.onCancel = { work.cancel() }
        try await withTaskCancellationHandler {
            try await work.value
        } onCancel: {
            work.cancel()
        }
    }

    static func signOut(fields: [String: String]) async {
        await EntraCredentialResolver.shared.signOut(fields: fields)
    }
}
