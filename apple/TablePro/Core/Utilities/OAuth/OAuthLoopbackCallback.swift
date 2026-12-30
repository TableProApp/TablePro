//
//  OAuthLoopbackCallback.swift
//  TablePro
//

import Foundation
import TableProHTTP

// Only the redirect carrying this sign-in's `state` settles it (RFC 6749 section 4.1.2, RFC 8252 section 7.3).
enum OAuthLoopbackCallback: Sendable, Equatable {
    case code(String)
    case denied(error: String, description: String?)
    case ignore

    static let unknownError = "unknown_error"

    private static let maximumErrorLength = 300

    static func parse(requestHead: String, path: String, expectedState: String) -> OAuthLoopbackCallback {
        guard !expectedState.isEmpty,
              !path.isEmpty,
              let target = LoopbackRedirectRequest.getTarget(requestHead),
              let components = URLComponents(string: target),
              components.host == nil,
              components.path == path
        else {
            return .ignore
        }
        let items = components.queryItems ?? []
        guard let state = LoopbackRedirectRequest.singleValue(named: "state", in: items),
              LoopbackRedirectRequest.constantTimeEquals(state, expectedState)
        else {
            return .ignore
        }
        if items.contains(where: { $0.name == "error" }) {
            let error = LoopbackRedirectRequest.singleValue(named: "error", in: items).flatMap(sanitized) ?? unknownError
            let formItems = LoopbackRedirectRequest.formDecodedItems(in: components)
            let description = LoopbackRedirectRequest.singleValue(named: "error_description", in: formItems).flatMap(sanitized)
            return .denied(error: error, description: description)
        }
        if let code = LoopbackRedirectRequest.singleValue(named: "code", in: items), !code.isEmpty {
            return .code(code)
        }
        return .ignore
    }

    // RFC 6749 allows only printable ASCII other than `"` and `\` in `error` and `error_description`.
    private static func sanitized(_ value: String) -> String? {
        let allowed = value.unicodeScalars.filter { scalar in
            (0x20...0x7E).contains(scalar.value) && scalar != "\"" && scalar != "\\"
        }
        let text = String(String.UnicodeScalarView(allowed.prefix(maximumErrorLength)))
            .trimmingCharacters(in: .whitespaces)
        return text.isEmpty ? nil : text
    }
}
