import Foundation
import TableProCoreTypes
import TableProDatabase
@testable import TableProMobile
import TableProPluginKit
import Testing

@Suite("Connection error classification")
struct ConnectionErrorClassifierTests {
    @Test("A previous session still closing keeps its own category, whatever words its message holds")
    func stillClosingIsNotReadAsText() {
        let error = ErrorClassifier.classify(
            ConnectionError.previousSessionStillClosing,
            context: ErrorContext(operation: "connect", host: "db.example.com", sshEnabled: true)
        )

        #expect(error.category == .system)
        #expect(error.title == String(localized: "Still Closing"))
        #expect(error.message == String(localized: "The previous session has not finished closing."))
        #expect(error.recovery == String(localized: "Try again in a moment."))
    }

    @Test(
        "An error no rule names says what was being done",
        arguments: [
            ("testConnection", String(localized: "Couldn't Connect")),
            ("insertRow", String(localized: "Couldn't Add the Row")),
            ("saveChanges", String(localized: "Couldn't Save the Row")),
            ("deleteRow", String(localized: "Couldn't Delete the Row")),
            ("somethingNew", String(localized: "Couldn't Complete the Action"))
        ]
    )
    func unnamedErrorSaysWhatFailed(operation: String, title: String) {
        let error = ErrorClassifier.classify(UnnamedFailure(), context: ErrorContext(operation: operation))

        #expect(error.category == .system)
        #expect(error.title == title)
        #expect(error.message == "Out of memory")
    }

    @Test("A database the server doesn't have is a failed connection, not a missing table", arguments: [
        "connect", "reconnect", "testConnection"
    ])
    func missingDatabaseIsAFailedConnection(operation: String) {
        let refusal = PostgreSQLError.connectionFailed("FATAL:  database \"shop\" does not exist\n")
        let refused = ErrorClassifier.classify(refusal, context: ErrorContext(operation: operation, databaseType: .postgresql))
        let queried = ErrorClassifier.classify(refusal, context: ErrorContext(operation: "executeQuery"))

        #expect(refused.title == String(localized: "Couldn't Connect"))
        #expect(refused.recovery == nil)
        #expect(refused.message == "PostgreSQL connection failed: FATAL:  database \"shop\" does not exist")
        #expect(queried.category == .query)
    }

    @Test("A server's message shows without the line breaks and tabs a terminal needs")
    func serverMessageIsLaidOutForTheScreen() {
        let refusal = PostgreSQLError.connectionFailed("Connection refused\n\tIs the server running on that host?\n")

        #expect(refusal.localizedDescription == "PostgreSQL connection failed: Connection refused\nIs the server running on that host?")
    }

    private struct UnnamedFailure: LocalizedError {
        var errorDescription: String? { "Out of memory" }
    }

    @Test("SSH being unavailable is a configuration problem, not a tunnel that failed")
    func sshNotSupportedIsConfiguration() {
        let error = ErrorClassifier.classify(
            ConnectionError.sshNotSupported,
            context: ErrorContext(operation: "connect")
        )

        #expect(error.category == .config)
        #expect(error.title == String(localized: "SSH Unavailable"))
        #expect(error.recovery == String(localized: "Turn off the SSH tunnel for this connection."))
    }

    @Test("A Kerberos connection is a configuration problem that points back to the Mac, and retrying cannot help")
    func kerberosIsConfiguration() {
        let error = ErrorClassifier.classify(
            ConnectionError.kerberosNotSupported,
            context: ErrorContext(operation: "connect", host: "db.corp.example.com")
        )

        #expect(error.category == .config)
        #expect(error.title == String(localized: "Kerberos Unavailable"))
        #expect(error.message == ConnectionError.kerberosNotSupported.localizedDescription)
        #expect(!error.canRetry)
    }

    @Test("A Mac socket connection is a configuration problem that points back to the Mac")
    func localSocketIsConfiguration() {
        let error = ErrorClassifier.classify(
            ConnectionError.localSocketNotSupported,
            context: ErrorContext(operation: "connect", host: "localhost")
        )

        #expect(error.category == .config)
        #expect(error.title == String(localized: "Socket Unavailable"))
        #expect(error.message == ConnectionError.localSocketNotSupported.localizedDescription)
        #expect(error.recovery == String(localized: "Open it on the Mac, or change it there to connect by host and port."))
    }

    @Test("A DuckDB Connection Type this device cannot open names it and points to Local File on the Mac")
    func connectionTypeIsConfiguration() {
        let error = ErrorClassifier.classify(
            ConnectionError.connectionTypeNotSupported("MotherDuck"),
            context: ErrorContext(operation: "connect")
        )

        #expect(error.category == .config)
        #expect(error.title == String(localized: "Connection Type Unavailable"))
        #expect(error.message.contains("MotherDuck"))
        #expect(error.recovery == String(localized: "Open it in TablePro on the Mac, or change its Connection Type there to Local File."))
    }

    @Test("A type with no driver here points to the Mac and names the type")
    func driverNotFoundPointsToTheMac() {
        let error = ErrorClassifier.classify(
            ConnectionError.driverNotFound("Cassandra"),
            context: ErrorContext(operation: "connect")
        )

        #expect(error.category == .config)
        #expect(error.title == String(localized: "Opens on Mac Only"))
        #expect(error.message.contains("Cassandra"))
        #expect(error.recovery == String(localized: "Open it in TablePro on your Mac."))
    }

    @Test(
        "A refusal from the device offers no Try Again",
        arguments: [ConnectionError.driverNotFound("MongoDB"), .localSocketNotSupported, .connectionTypeNotSupported("MotherDuck")]
    )
    func refusalCannotRetry(_ refusal: ConnectionError) {
        #expect(!ErrorClassifier.connectionFailure(refusal).canRetry)
    }

    @Test("A session that is gone can be retried")
    func notConnectedCanRetry() {
        #expect(ErrorClassifier.connectionFailure(.notConnected).canRetry)
    }

    // Edit Connection is always there where the caller gives it, since a wrong password fails the same way again.
    @Test("A failed connect offers Try Again and Edit Connection, and nothing the caller cannot do")
    func failedConnectOffersEdit() {
        let refused = ErrorClassifier.classify(
            RefusedSignIn(), context: ErrorContext(operation: "connect", databaseType: .mysql, host: "db.example.com")
        )

        #expect(refused.category == .auth)
        #expect(ErrorRecoveryAction.actions(for: refused, canRetry: true, canEdit: true) == [.retry, .editConnection])
        #expect(ErrorRecoveryAction.actions(for: refused, canRetry: true, canEdit: false) == [.retry])
        #expect(ErrorRecoveryAction.actions(for: refused, canRetry: false, canEdit: true) == [.editConnection])
    }

    @Test("An error the form fixes leads with Edit Connection")
    func editorErrorLeadsWithEdit() {
        let error = ErrorClassifier.connectionFailure(.sslModeNotSupported(mode: "Verify CA", typeName: "Redis"))

        #expect(ErrorRecoveryAction.actions(for: error, canRetry: false, canEdit: true) == [.editConnection])
        let untrusted = ErrorClassifier.tlsFailure(.untrustedCertificate(serverMessage: "self-signed"))
        #expect(ErrorRecoveryAction.actions(for: untrusted, canRetry: true, canEdit: true) == [.editConnection, .retry])
    }

    @Test("A dial the Local Network switch refused leads with Open Settings")
    func blockedLocalNetworkLeadsWithSettings() {
        let error = ErrorClassifier.classify(
            LocalNetworkPermissionError.unavailable, context: ErrorContext(operation: "connect", host: "192.168.1.20")
        )

        #expect(error.localNetwork == .blocked)
        #expect(ErrorRecoveryAction.actions(for: error, canRetry: true, canEdit: true) == [.openSettings, .editConnection, .retry])
    }

    @Test("A timeout on a local host may be the Local Network switch, so Open Settings comes last; one elsewhere has none")
    func localTimeoutOffersSettingsLast() {
        let local = ErrorClassifier.classify(TimedOut(), context: ErrorContext(operation: "connect", host: "192.168.1.20"))
        let remote = ErrorClassifier.classify(TimedOut(), context: ErrorContext(operation: "connect", host: "db.example.com"))

        #expect(local.localNetwork == .suspected)
        #expect(ErrorRecoveryAction.actions(for: local, canRetry: true, canEdit: true) == [.retry, .editConnection, .openSettings])
        #expect(remote.localNetwork == nil)
        #expect(ErrorRecoveryAction.actions(for: remote, canRetry: true, canEdit: true) == [.retry, .editConnection])
    }

    @Test("A session that is gone is reported with a way back")
    func notConnectedOffersAWayBack() {
        let error = ErrorClassifier.classify(
            ConnectionError.notConnected,
            context: ErrorContext(operation: "switchDatabase")
        )

        #expect(error.category == .system)
        #expect(error.title == String(localized: "Not Connected"))
        #expect(error.recovery == String(localized: "Reconnect and try again."))
    }

    @Test("A jump host or username failure is an SSH failure by its case, with a way to fix it", arguments: [
        (
            SSHTunnelError.usernameMissing(host: "bastion.internal"),
            String(localized: "Edit the connection and enter the username under SSH Server or Jump Hosts.")
        ),
        (
            SSHTunnelError.jumpHostNeedsKey(host: "bastion.internal"),
            String(localized: "Edit the connection and set a key for this jump host under Jump Hosts.")
        ),
        (
            SSHTunnelError.jumpHostSharedKeyMissing(host: "bastion.internal"),
            String(localized: "Edit the connection and set a key for this jump host under Jump Hosts.")
        ),
        (
            SSHTunnelError.jumpHostFailed(host: "bastion.internal", reason: "Connection timed out"),
            String(localized: "Check this jump host's address, port, username and key under Jump Hosts.")
        ),
        (
            SSHTunnelError.jumpHostKeysUnreadable("Keychain retrieve failed: -25300"),
            String(localized: "Try again. If it keeps failing, update TablePro on this device.")
        )
    ])
    func jumpHostFailuresAreSSH(error: SSHTunnelError, recovery: String) {
        let classified = ErrorClassifier.classify(
            error,
            context: ErrorContext(operation: "connect", host: "db.internal", sshEnabled: true)
        )

        #expect(classified.category == .ssh)
        #expect(classified.title == String(localized: "SSH Tunnel Failed"))
        #expect(classified.message == error.localizedDescription)
        #expect(classified.recovery == recovery)
    }

    @Test("A jump host error names the host it is about")
    func jumpHostErrorsNameTheHost() {
        let errors: [SSHTunnelError] = [
            .usernameMissing(host: "bastion.internal"),
            .jumpHostNeedsKey(host: "bastion.internal"),
            .jumpHostSharedKeyMissing(host: "bastion.internal"),
            .jumpHostFailed(host: "bastion.internal", reason: "Connection timed out")
        ]

        for error in errors {
            #expect(error.localizedDescription.contains("bastion.internal"))
        }
    }

    @Test("A TLS refusal is read by its case and leads to the connection's SSL Mode", arguments: [
        (SSLHandshakeError.serverRequiresPlaintext(serverMessage: "server does not support it"), "Server Has No TLS"),
        (.serverRejectedPlaintext(serverMessage: "insecure transport"), "Server Requires TLS"),
        (.hostnameMismatch(serverMessage: "Hostname verification failed"), "Certificate Name Mismatch"),
        (.untrustedCertificate(serverMessage: "self-signed certificate"), "Certificate Not Trusted"),
        (.cipherMismatch(serverMessage: "wrong version number"), "TLS Handshake Failed")
    ])
    func tlsFailureByCase(error: SSLHandshakeError, title: String) {
        let classified = ErrorClassifier.classify(error, context: ErrorContext(operation: "connect", host: "db.example.com"))

        #expect(classified.category == .config)
        #expect(classified.title == title)
        #expect(classified.opensEditor)
        #expect(classified.message.contains(error.serverMessage))
    }
}

nonisolated private struct RefusedSignIn: LocalizedError {
    var errorDescription: String? { "Access denied for user 'app'@'%' (using password: YES)" }
}

nonisolated private struct TimedOut: LocalizedError {
    var errorDescription: String? { "Connection timed out" }
}
