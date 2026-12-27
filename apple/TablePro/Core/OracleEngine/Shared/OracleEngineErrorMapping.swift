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
            return .queryFailed(serverText(info))
        case "driver.busy":
            return .sessionLimitReached
        case "driver.editor_session_busy":
            return .sessionBusy
        case "driver.decode":
            return .valueUnreadable(detail: info.message)
        case "unsupported.editor_command":
            return .unfilledParameters
        case "app_sql.several_statements":
            return .severalStatements
        case "app_sql.condition_ends_statement":
            return .conditionEndsStatement
        case "unsupported.query_plan":
            return .queryFailed(String(localized: "Oracle returned no plan for this statement."))
        case "config.oracle_network_encryption":
            return .nativeEncryptionRequired
        case "config.client_identity_incomplete":
            return .clientIdentityIncomplete
        case "unsupported.minimum_version":
            return .versionNotSupported
        case "unsupported.password_verifier":
            return .verifierUnsupported(detail: "")
        case "unsupported.incomplete_table_script":
            return .tableScriptIncomplete
        case "unsupported.partitioned_table_script":
            return .tableScriptPartitioned
        case "unsupported.script_runs_commands":
            return .scriptRunsCommands
        case let code where code.hasPrefix("unsupported.") || code.hasPrefix("engine."):
            return .unavailable
        default:
            return redirectFailure(for: info)
        }
    }

    private static func redirectFailure(for info: ErrorInfo) -> OracleEngineFailure? {
        let target = info.redirect.map { "\($0.host):\($0.port)" }
        return switch info.code {
        case "redirect.unreadable": .listenerRedirectFailed(.unreadable, target: nil)
        case "redirect.not_forwarded": .listenerRedirectFailed(.throughTunnel, target: target)
        case "redirect.needs_tls": .listenerRedirectFailed(.needsTLS, target: target)
        case "redirect.too_many": .listenerRedirectFailed(.tooManyRedirects, target: target)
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
            return info.timeout == .connect ? .connectTimedOut : .loginTimedOut
        case "driver.protocol":
            return encryptionDetail(info).map { .nativeEncryptionFailed(detail: $0) } ?? .connectionFailed(info.message)
        default:
            return transportFailure(for: info)
        }
    }

    private static func refusal(for info: ErrorInfo) -> OracleEngineFailure {
        guard let number = serverNumber(info) else {
            return info.server == nil ? .listenerRefused(code: nil) : .connectionFailed(serverText(info))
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
            return info.timeout == .lockWait ? .lockWaitTimedOut : .queryTimedOut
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
        guard let code = info.server?.code, code.hasPrefix("ORA-") else { return nil }
        return Int(code.dropFirst(4))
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
