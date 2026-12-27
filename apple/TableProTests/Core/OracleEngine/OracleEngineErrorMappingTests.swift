import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

struct OracleEngineErrorMappingTests {
    private typealias Stage = OracleEngineErrorMapping.Stage

    private func info(
        _ code: String,
        outer: String? = nil,
        message: String = "",
        server: ServerMessage? = nil,
        tls: TlsFailureTag? = nil,
        redirect: NetworkAddress? = nil,
        timeout: TimeoutPhaseTag? = nil
    ) -> ErrorInfo {
        ErrorInfo(
            code: code, codes: [outer ?? code, code], message: message, server: server,
            path: nil, secret: nil, hostKey: nil, tlsFailure: tls, redirect: redirect, timeout: timeout
        )
    }

    private func server(_ code: String?, _ message: String) -> ServerMessage {
        ServerMessage(message: message, code: code, sqlstate: nil, detail: nil, hint: nil, position: nil)
    }

    private func failure(_ info: ErrorInfo, at stage: Stage) -> OracleEngineFailure? {
        (OracleEngineErrorMapping(stage: stage).error(for: CoreError.Failed(info: info)) as? OracleEngineError)?.failure
    }

    private let login = Stage.login(namesSID: false)
    private let statement = Stage.statement(heldTransaction: false)

    @Test("A cancelled call is a cancellation, whichever way the core says so")
    func cancellation() {
        let mapping = OracleEngineErrorMapping(stage: statement)
        #expect(mapping.error(for: CoreError.Cancelled) is CancellationError)
        #expect(mapping.error(for: info("driver.cancelled")) is CancellationError)
    }

    @Test("The server's number stands before its words, once")
    func serverText() {
        let bare = failure(info("driver.server", server: server("ORA-00942", "table or view does not exist")), at: statement)
        let numbered = failure(info("driver.server", server: server("ORA-00942", "ORA-00942: gone")), at: statement)
        #expect(bare == .queryFailed("ORA-00942: table or view does not exist"))
        #expect(numbered == .queryFailed("ORA-00942: gone"))
    }

    @Test("A wrong password reads as the server worded it")
    func wrongPassword() {
        let refused = info("driver.auth", server: server("ORA-01017", "invalid username/password; logon denied"))
        #expect(failure(refused, at: login) == .queryFailed("ORA-01017: invalid username/password; logon denied"))
    }

    // iOS offers the other identifier kind by these numbers.
    @Test("An unknown identifier names the kind that was sent")
    func unknownIdentifier() {
        let unknown = info("driver.database_not_found")
        let service = failure(unknown, at: .login(namesSID: false))
        let sid = failure(unknown, at: .login(namesSID: true))
        #expect(service?.message.contains("ORA-12514") == true)
        #expect(sid?.message.contains("ORA-12505") == true)
    }

    @Test("A listener refusal keeps its number, and one without a number the server's words")
    func listenerRefusal() {
        let numbered = info("driver.login_refused", server: server("ORA-12519", "no handler"))
        let worded = info("driver.login_refused", server: server(nil, "not today"))
        #expect(failure(numbered, at: login) == .listenerRefused(code: 12_519))
        #expect(failure(worded, at: login) == .connectionFailed("not today"))
        #expect(failure(info("driver.login_refused"), at: login) == .listenerRefused(code: nil))
    }

    @Test("A redirect names the address the listener sent the connection to", arguments: [
        ("redirect.not_forwarded", OracleRedirectFailure.throughTunnel), ("redirect.needs_tls", .needsTLS),
        ("redirect.too_many", .tooManyRedirects),
    ])
    func redirects(code: String, expected: OracleRedirectFailure) {
        let sent = info(code, outer: "driver.transport", redirect: NetworkAddress(host: "node2", port: 1_522))
        #expect(failure(sent, at: login) == .listenerRedirectFailed(expected, target: "node2:1522"))
    }

    @Test("A timeout says what it was waiting for")
    func timeouts() {
        #expect(failure(info("driver.timeout", timeout: .connect), at: login) == .connectTimedOut)
        #expect(failure(info("driver.timeout", timeout: .login), at: login) == .loginTimedOut)
        #expect(failure(info("driver.timeout", timeout: .lockWait), at: statement) == .lockWaitTimedOut)
        #expect(failure(info("driver.timeout", timeout: .statement), at: statement) == .queryTimedOut)
    }

    @Test("A write a read-only database refused shows the server's words")
    func readOnly() {
        let refused = info("driver.read_only", message: "log text", server: server("ORA-16000", "database open for read-only access"))
        #expect(failure(refused, at: statement) == .queryFailed("ORA-16000: database open for read-only access"))
    }

    @Test("What cuts a login short has its own sentence", arguments: [
        ("driver.connection_lost", OracleEngineFailure.loginDropped),
        ("driver.timeout", .loginTimedOut),
        ("transport.refused", .connectionRefused),
        ("transport.timeout", .connectTimedOut),
        ("config.oracle_network_encryption", .nativeEncryptionRequired),
        ("config.client_identity_incomplete", .clientIdentityIncomplete),
        ("unsupported.minimum_version", .versionNotSupported),
        ("unsupported.password_verifier", .verifierUnsupported(detail: "")),
    ])
    func loginFailures(code: String, expected: OracleEngineFailure) {
        #expect(failure(info(code), at: login) == expected)
    }

    @Test("Encryption the server insists on and the driver lacks is told from a bad protocol")
    func nativeEncryption() {
        let named = info("driver.login_refused", server: server("ORA-12650", "no common algorithm"))
        let spoken = info("driver.protocol", message: "protocol error: network encryption: no shared cipher")
        #expect(failure(named, at: login) == .nativeEncryptionFailed(detail: "ORA-12650: no common algorithm"))
        #expect(failure(spoken, at: login) == .nativeEncryptionFailed(detail: "no shared cipher"))
    }

    @Test("A lost link says whether it took a transaction with it")
    func lostConnection() {
        let lost = info("driver.connection_lost")
        #expect(failure(lost, at: .statement(heldTransaction: false)) == .connectionClosed)
        #expect(failure(lost, at: .statement(heldTransaction: true)) == .transactionLost)
    }

    @Test("What a statement can end with besides the server's words", arguments: [
        ("driver.busy", OracleEngineFailure.sessionLimitReached),
        ("driver.editor_session_busy", .sessionBusy),
        ("driver.protocol", .protocolError),
        ("unsupported.editor_command", .unfilledParameters),
        ("unsupported.incomplete_table_script", .tableScriptIncomplete),
        ("unsupported.partitioned_table_script", .tableScriptPartitioned),
        ("unsupported.script_runs_commands", .scriptRunsCommands),
        ("app_sql.several_statements", .severalStatements),
        ("app_sql.condition_ends_statement", .conditionEndsStatement),
        ("unsupported.object_definitions", .unavailable),
        ("engine.no_debugger", .unavailable),
    ])
    func statementFailures(code: String, expected: OracleEngineFailure) {
        #expect(failure(info(code), at: statement) == expected)
    }

    @Test("A TLS failure keeps the kind the app words", arguments: [
        TlsFailureTag.unknownIssuer, .nameMismatch, .serverRefusedTls, .serverRequiresTls, .clientIdentityInvalid,
    ])
    func tlsKinds(tag: TlsFailureTag) {
        let error = OracleEngineErrorMapping(stage: login).error(for: info("transport.tls", message: "detail", tls: tag))
        switch (tag, error as? SSLHandshakeError) {
        case (.unknownIssuer, .untrustedCertificate), (.nameMismatch, .hostnameMismatch),
             (.serverRefusedTls, .serverRequiresPlaintext), (.serverRequiresTls, .serverRejectedPlaintext),
             (.clientIdentityInvalid, .clientKeyInvalid):
            break
        default:
            Issue.record("\(tag) became \(error)")
        }
    }

    @Test("Every failure has a sentence, and none shows the core's log text or a client library's name", arguments: [
        OracleEngineFailure.notConnected, .loginDropped, .loginTimedOut, .versionNotSupported, .nativeEncryptionRequired,
        .certificateAuthorityRequired, .clientIdentityIncomplete, .queryTimedOut, .queryTimedOutUnconfirmed, .lockWaitTimedOut,
        .sessionLimitReached, .sessionBusy, .connectionClosed, .transactionLost, .protocolError, .unfilledParameters, .unavailable,
        .listenerRedirectFailed(.throughTunnel, target: "node2:1521"), .listenerRedirectFailed(.throughTunnel, target: nil),
        .listenerRedirectFailed(.tooManyRedirects, target: nil), .connectionFailed(""), .queryFailed(""),
    ])
    func everyFailureHasASentence(failure: OracleEngineFailure) {
        let message = OracleEngineError(failure).pluginErrorMessage
        #expect(message.count > 10)
        #expect(!message.contains("DPY-"))
        #expect(!message.contains("NIO"))
    }
}
