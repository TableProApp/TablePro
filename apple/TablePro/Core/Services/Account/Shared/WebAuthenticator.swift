//
//  WebAuthenticator.swift
//  TablePro
//

import AuthenticationServices
import Foundation
import os

@MainActor
internal protocol WebAuthenticating: Sendable {
    func authenticate(url: URL, callbackScheme: String) async throws(AccountError) -> URL
    // The core stopped waiting, on its timeout or a cancel: the sheet closes and authenticate returns.
    func cancel()
}

extension WebAuthenticating {
    func cancel() {}
}

// Opens the account pages in an ASWebAuthenticationSession sheet over the anchor's window and returns the
// app.tablepro: redirect.
@MainActor
internal final class WebAuthenticationSessionAuthenticator: NSObject, WebAuthenticating,
    ASWebAuthenticationPresentationContextProviding {
    private let anchor: () -> ASPresentationAnchor?
    private var session: ASWebAuthenticationSession?
    private var answer: Answer?
    private var isCanceled = false

    init(anchor: @escaping () -> ASPresentationAnchor?) {
        self.anchor = anchor
    }

    func authenticate(url: URL, callbackScheme: String) async throws(AccountError) -> URL {
        // Canceled before the core got this far: the browser never opens for a sign-in that is gone.
        guard !isCanceled else { throw .canceled }
        let result: Result<URL, AccountError> = await withCheckedContinuation { continuation in
            let answer = Answer(continuation)
            let completion: ASWebAuthenticationSession.CompletionHandler = { url, error in
                if let url {
                    answer.finish(.success(url))
                } else if (error as? ASWebAuthenticationSessionError)?.code == .canceledLogin {
                    answer.finish(.failure(.canceled))
                } else {
                    answer.finish(.failure(.network(error?.localizedDescription ?? "")))
                }
            }
            let session: ASWebAuthenticationSession
            if #available(macOS 14.4, iOS 17.4, *) {
                session = ASWebAuthenticationSession(
                    url: url,
                    callback: .customScheme(callbackScheme),
                    completionHandler: completion
                )
            } else {
                session = ASWebAuthenticationSession(
                    url: url,
                    callbackURLScheme: callbackScheme,
                    completionHandler: completion
                )
            }
            session.presentationContextProvider = self
            self.session = session
            self.answer = answer
            if !session.start() {
                answer.finish(.failure(.canceled))
            }
        }
        session = nil
        answer = nil
        return try result.get()
    }

    func cancel() {
        isCanceled = true
        session?.cancel()
        // The wait ends here whether or not the session calls back after cancel().
        answer?.finish(.failure(.canceled))
    }

    // Resumes the wait once, from the session's callback or from cancel, whichever comes first.
    private final class Answer: Sendable {
        private let continuation: OSAllocatedUnfairLock<CheckedContinuation<Result<URL, AccountError>, Never>?>

        init(_ continuation: CheckedContinuation<Result<URL, AccountError>, Never>) {
            self.continuation = OSAllocatedUnfairLock(initialState: continuation)
        }

        func finish(_ result: Result<URL, AccountError>) {
            let pending = continuation.withLock { pending in
                defer { pending = nil }
                return pending
            }
            pending?.resume(returning: result)
        }
    }

    nonisolated func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        MainActor.assumeIsolated {
            anchor() ?? ASPresentationAnchor()
        }
    }
}
