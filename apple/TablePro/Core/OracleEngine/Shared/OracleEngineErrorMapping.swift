import Foundation
import TableProFFI
import TableProPluginKit

// Which sentence an error of the core gets, by its codes. `message` is English for the log, so it is shown only where
// no code or server text says more.
nonisolated struct OracleEngineErrorMapping {
    enum Stage: Equatable {
        case login(namesSID: Bool)
        case statement(heldTransaction: Bool)
    }

    let stage: Stage

    func error(for error: any Error) -> any Error {
        guard let core = error as? CoreError else { return error }
        switch core {
        case .Cancelled:
            return CancellationError()
        case .Failed(let info):
            return self.error(for: info)
        }
    }

    func error(for info: ErrorInfo) -> any Error {
        if info.codes.contains("cancelled") || info.codes.contains("driver.cancelled") {
            return CancellationError()
        }
        if let tlsFailure = info.tlsFailure {
            return Self.handshakeError(tlsFailure, detail: info.message)
        }
        return OracleEngineError(failure(for: info))
    }

    private func failure(for info: ErrorInfo) -> OracleEngineFailure {
        if let shared = Self.sharedFailure(for: info) { return shared }
        switch stage {
        case .login(let namesSID):
            return Self.loginFailure(for: info, namesSID: namesSID)
        case .statement(let heldTransaction):
            return Self.statementFailure(for: info, heldTransaction: heldTransaction)
        }
    }

    // MARK: - Any stage

    private static func sharedFailure(for info: ErrorInfo) -> OracleEngineFailure? {
        switch info.code {
        case "driver.server", "driver.auth":
            return serverNumber(info) == 28_040
                ? .verifierUnsupported(detail: serverText(info))
                : .queryFailed(serverText(info))
        case "driver.read_only":
            // The core keeps the server's words in the message alone.
            return .queryFailed(info.message)
        case "driver.busy", "driver.editor_session_busy":
            return .sessionLimitReached
        case "driver.decode":
            return .valueUnreadable(detail: info.message)
        case "unsupported.editor_command":
            return .unfilledParameters
        case "unsupported.query_plan":
            return .queryFailed(String(localized: "Oracle returned no plan for this statement."))
        case "config.oracle_network_encryption":
            return .nativeEncryptionRequired
        case "config.client_identity_incomplete":
            return .clientIdentityIncomplete
        case let code where code.hasPrefix("unsupported."):
            return .unavailable
        default:
            return redirectFailure(for: info)
        }
    }

    private static func redirectFailure(for info: ErrorInfo) -> OracleEngineFailure? {
        switch info.code {
        case "redirect.unreadable": .listenerRedirectFailed(.unreadable, target: nil)
        case "redirect.not_forwarded": .listenerRedirectFailed(.throughTunnel, target: info.path)
        case "redirect.needs_tls": .listenerRedirectFailed(.needsTLS, target: info.path)
        case "redirect.too_many": .listenerRedirectFailed(.tooManyRedirects, target: info.path)
        default: nil
        }
    }

    // MARK: - Login

    private static func loginFailure(for info: ErrorInfo, namesSID: Bool) -> OracleEngineFailure {
        switch info.code {
        case "driver.login_refused":
            return refusal(for: info)
        case "driver.database_not_found":
            return .listenerRefused(code: namesSID ? 12_505 : 12_514)
        case "driver.connection_lost":
            return .loginDropped
        case "driver.timeout":
            return .loginTimedOut
        case "driver.protocol":
            return encryptionDetail(info).map { .nativeEncryptionFailed(detail: $0) } ?? .connectionFailed(info.message)
        default:
            return transportFailure(for: info)
        }
    }

    private static func refusal(for info: ErrorInfo) -> OracleEngineFailure {
        guard let number = serverNumber(info) else {
            // The client library's own text, which names the listener's number in "Similar to ORA-12516".
            guard let number = trailingNumber(in: info.server?.message ?? "", after: "Similar to ORA-") else {
                return .versionNotSupported
            }
            return .listenerRefused(code: number)
        }
        switch number {
        case 12_269, 12_649, 12_650, 12_660:
            return .nativeEncryptionFailed(detail: serverText(info))
        case 12_500...12_540:
            return .listenerRefused(code: number)
        default:
            return .connectionFailed(serverText(info))
        }
    }

    private static func transportFailure(for info: ErrorInfo) -> OracleEngineFailure {
        switch info.code {
        case "transport.refused":
            return .connectionRefused
        case "transport.name_resolution":
            return .connectionFailed(String(localized: "the host name could not be resolved"))
        case "transport.timeout":
            return .connectTimedOut
        default:
            return .connectionFailed(info.message)
        }
    }

    // MARK: - Statement

    private static func statementFailure(for info: ErrorInfo, heldTransaction: Bool) -> OracleEngineFailure {
        switch info.code {
        case "driver.connection_lost":
            return heldTransaction ? .transactionLost : .connectionClosed
        case "driver.protocol":
            return heldTransaction ? .transactionLost : .protocolError
        case "driver.timeout":
            // The run's own limit is an outcome of its own, so what is left is a lock (ORA-00054, ORA-30006).
            return .lockWaitTimedOut
        case "driver.login_refused", "driver.database_not_found":
            return refusal(for: info)
        default:
            return info.codes.first == "driver.transport" ? transportFailure(for: info) : .queryFailed(info.message)
        }
    }

    // MARK: - Server text

    // The core takes the number out of the text; a person looks it up with it.
    static func serverText(_ info: ErrorInfo) -> String {
        guard let server = info.server else { return info.message }
        guard let code = server.code, !server.message.hasPrefix(code) else { return server.message }
        return "\(code): \(server.message)"
    }

    static func serverNumber(_ info: ErrorInfo) -> Int? {
        trailingNumber(in: info.server?.code ?? "", after: "ORA-")
    }

    private static func trailingNumber(in text: String, after marker: String) -> Int? {
        guard let range = text.range(of: marker) else { return nil }
        return Int(text[range.upperBound...].prefix(while: \.isNumber))
    }

    private static func encryptionDetail(_ info: ErrorInfo) -> String? {
        info.message.range(of: "network encryption: ").map { String(info.message[$0.upperBound...]) }
    }

    // MARK: - TLS

    static func handshakeError(_ failure: TlsFailureTag, detail: String) -> SSLHandshakeError {
        switch failure {
        case .unknownIssuer, .expired, .notYetValid, .revoked, .caFileInvalid:
            return .untrustedCertificate(serverMessage: detail)
        case .nameMismatch:
            return .hostnameMismatch(serverMessage: detail)
        case .serverRefusedTls:
            return .serverRequiresPlaintext(serverMessage: detail)
        case .serverRequiresTls:
            return .serverRejectedPlaintext(serverMessage: detail)
        case .handshakeRejected:
            return rejectedHandshake(detail)
        case .clientIdentityInvalid:
            return .clientKeyInvalid(serverMessage: detail)
        case .serverRefusedStrict, .serverRequiresStrict, .other:
            return .unknown(serverMessage: detail)
        }
    }

    // The alert is the only thing that tells a missing client certificate from a cipher the server refuses.
    private static func rejectedHandshake(_ detail: String) -> SSLHandshakeError {
        let alert = detail.lowercased().filter { $0.isLetter }
        if alert.contains("certificate") { return .clientCertRequired(serverMessage: detail) }
        if alert.contains("handshakefailure") || alert.contains("protocolversion") || alert.contains("insufficientsecurity") {
            return .cipherMismatch(serverMessage: detail)
        }
        return .unknown(serverMessage: detail)
    }
}
