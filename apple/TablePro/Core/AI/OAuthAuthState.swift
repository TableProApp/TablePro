//
//  OAuthAuthState.swift
//  TablePro
//

enum OAuthAuthState: Sendable, Equatable {
    case signedOut
    case signingIn
    case signedIn(identity: String)

    var isSignedIn: Bool {
        if case .signedIn = self { return true }
        return false
    }
}

extension CopilotService {
    var oauthState: OAuthAuthState {
        switch authState {
        case .signedOut:
            return .signedOut
        case .signingIn:
            return .signingIn
        case .signedIn(let username):
            return .signedIn(identity: username)
        }
    }
}

extension ChatGPTCodexService {
    var oauthState: OAuthAuthState {
        switch authState {
        case .signedOut:
            return .signedOut
        case .signingIn:
            return .signingIn
        case .signedIn(let email, _):
            return .signedIn(identity: email)
        }
    }
}
