//
//  ChatGPTCodexCallbackServer.swift
//  TablePro
//
//  Ephemeral loopback HTTP server that captures the OAuth authorization code
//  redirected to http://localhost:1455/auth/callback during ChatGPT sign-in.
//

import Foundation
import os
import TableProHTTP

final class ChatGPTCodexCallbackServer: Sendable {
    enum ServerError: Error, LocalizedError, Equatable {
        case portInUse
        case timedOut
        case authorizationDenied(error: String, description: String?)

        var errorDescription: String? {
            switch self {
            case .portInUse:
                return String(localized: "Port 1455 is in use. Quit the Codex CLI or another sign-in and try again.")
            case .timedOut:
                return String(localized: "Sign-in timed out. Please try again.")
            case .authorizationDenied(let error, let description):
                if error == "access_denied" {
                    guard let description else { return String(localized: "ChatGPT sign-in was denied.") }
                    return String(format: String(localized: "ChatGPT sign-in was denied: %@"), description)
                }
                return String(format: String(localized: "ChatGPT sign-in failed: %@"), description ?? error)
            }
        }
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ChatGPTCodexCallbackServer")
    static let callbackPath = URLComponents(string: ChatGPTCodex.redirectURI)?.path ?? ""

    private static let timeout: TimeInterval = 300
    private static let startTimeout: TimeInterval = 10

    private let listener: LoopbackRedirectListener<String>

    init(expectedState: String, port: UInt16 = ChatGPTCodex.redirectPort, headTimeout: TimeInterval = 5) {
        listener = LoopbackRedirectListener(port: port, headTimeout: headTimeout) { head in
            Self.answer(head, expectedState: expectedState)
        }
    }

    @discardableResult
    func start() async throws -> UInt16 {
        do {
            return try await listener.start(readyTimeout: Self.startTimeout)
        } catch LoopbackRedirectListenerError.timedOut {
            throw ServerError.timedOut
        } catch is LoopbackRedirectListenerError {
            throw ServerError.portInUse
        }
    }

    func waitForCode() async throws -> String {
        try await listener.outcome(timeout: Self.timeout, timeoutError: ServerError.timedOut)
    }

    func stop() {
        listener.stop()
    }

    private static func answer(_ head: Data, expectedState: String) -> LoopbackRedirectAnswer<String> {
        let text = LoopbackRedirectRequest.text(of: head)
        switch OAuthLoopbackCallback.parse(requestHead: text, path: callbackPath, expectedState: expectedState) {
        case .ignore:
            return .ignore(LoopbackRedirectPage.badRequest)
        case .code(let code):
            return .settle(successPage, .success(code))
        case .denied(let error, let description):
            logger.info("The ChatGPT sign-in redirect carried an OAuth error: \(error, privacy: .private)")
            return .settle(failurePage, .failure(ServerError.authorizationDenied(error: error, description: description)))
        }
    }

    private static let successPage = LoopbackRedirectPage.response(
        status: "200 OK",
        title: "Signed in to ChatGPT",
        message: "You can return to TablePro."
    )

    private static let failurePage = LoopbackRedirectPage.response(
        status: "200 OK",
        title: "Sign-in failed",
        message: "Please return to TablePro and try again."
    )
}
