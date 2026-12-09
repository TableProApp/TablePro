//
//  ConnectionFailureClassifierTests.swift
//  TableProTests
//
//  A cancelled connect must never be presented as an error, and a real failure
//  must keep the three strings the inline error pane renders.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProUIModels
import Testing

private struct ServerError: PluginDriverError {
    let pluginErrorMessage: String
    var pluginErrorCode: Int?
    var pluginSqlState: String?
}

struct ConnectionFailureClassifierTests {
    @Test("A refused login reads as one in each engine's own words", arguments: [
        "Login failed for user 'v-token-ro-1'.",
        "ORA-01017: invalid username/password; logon denied",
        "WRONGPASS invalid username-password pair or user is disabled.",
        "Provided username v-token-ro-1 and/or password are incorrect",
        "Incorrect username or password was specified.",
        "password authentication failed for user \"v-token-ro-1\"",
    ])
    func refusedLoginInEachEngine(message: String) {
        #expect(ConnectionFailureClassifier.isAuthenticationFailure(ServerError(pluginErrorMessage: message)))
    }

    @Test("A SQL Server login refused only while it upgrades, restarts or runs single-user is not a refused login", arguments: [
        "Login failed for user 'v-token-ro-1'. Reason: Server is in script upgrade mode. Only administrator can connect at this time.",
        "Login failed for user 'v-token-ro-1'. Reason: Server is in single user mode. Only one administrator can connect at this time.",
        "Cannot open database \"inventory\" requested by the login. The login failed.",
    ])
    func passingSQLServerRefusals(message: String) {
        #expect(!ConnectionFailureClassifier.isAuthenticationFailure(ServerError(pluginErrorMessage: message)))
    }

    @Test("A refused sign-in offers Edit Connection with Try Again, and keeps the server's own words")
    func refusedSignInOffersEditConnection() {
        let error = ServerError(
            pluginErrorMessage: "password authentication failed for user \"app\"",
            pluginSqlState: "28P01"
        )

        guard case .actionRequired(let info, let action) = ConnectionFailureClassifier.outcome(for: error) else {
            Issue.record("Expected Edit Connection to be offered")
            return
        }
        #expect(action == .editSignIn)
        #expect(action.title == String(localized: "Edit Connection…"))
        #expect(action.offersRetry)
        #expect(action.editsConnection)
        #expect(info == ConnectionFailureClassifier.info(for: error))
        #expect(info.title == nil)
        #expect(ConnectionFailureClassifier.recoveryAction(for: error, canEditConnection: false) == nil)
    }

    @Test("A sign-in refused by MySQL's code alone still offers Edit Connection")
    func mysqlAccessDeniedCodeOffersEditConnection() {
        let error = ServerError(pluginErrorMessage: "Access denied for user 'app'@'localhost'", pluginErrorCode: 1_045)

        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == .editSignIn)
    }

    @Test("A failure that is not a refused sign-in stays a plain failure")
    func unreachableServerIsNoSignInFix() {
        let error = ServerError(pluginErrorMessage: "could not connect to server: Connection refused")

        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == nil)
        #expect(ConnectionFailureClassifier.outcome(for: error) == .failed(ConnectionFailureClassifier.info(for: error)))
    }

    @Test("A plugin failure keeps its own fix even when its text reads like a refused sign-in")
    func pluginFixWinsOverSignInWords() {
        let error = PluginError.pluginLoadFailed(pluginId: "com.example.driver", pluginName: "Example", reason: "access denied")

        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == .openPluginSettings(pluginId: "com.example.driver"))
    }

    @Test("A plugin failure with no fix of its own is never sent to the connection's sign-in")
    func pluginFailureWithoutFixIsNoSignIn() {
        let error = PluginError.pluginInstallFailed(databaseType: "SQL Server", reason: "Access denied")

        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == nil)
    }

    @Test("Only the sign-in fix offers Try Again beside Edit Connection")
    func onlySignInEditOffersRetry() {
        #expect(ConnectionRecoveryAction.editSignIn.offersRetry)
        #expect(!ConnectionRecoveryAction.editConnection.offersRetry)
        #expect(ConnectionRecoveryAction.editConnection.editsConnection)
        #expect(!ConnectionRecoveryAction.installPlugin.editsConnection)
        #expect(RecoveryAction(ConnectionRecoveryAction.editSignIn) == .editConnection)
    }

    @Test("A Swift cancellation is a cancel, not a failure")
    func swiftCancellationIsCancelled() {
        #expect(ConnectionFailureClassifier.isUserCancelled(CancellationError()))
        #expect(ConnectionFailureClassifier.outcome(for: CancellationError()) == .cancelled)
    }

    @Test("A Cocoa user-cancelled error is a cancel")
    func cocoaUserCancelledIsCancelled() {
        let error = NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError)

        #expect(ConnectionFailureClassifier.isUserCancelled(error))
        #expect(ConnectionFailureClassifier.outcome(for: error) == .cancelled)
    }

    @Test("A declined pre-connect prompt is a cancel")
    func routerCancellationIsCancelled() {
        #expect(ConnectionFailureClassifier.isUserCancelled(TabRouterError.userCancelled))
        #expect(ConnectionFailureClassifier.outcome(for: TabRouterError.userCancelled) == .cancelled)
    }

    @Test("An extension that failed to load sends the user to the connection, with the loader's reason")
    func extensionFailureOffersEditConnection() {
        let item = LoadableExtension(path: "/opt/homebrew/lib/vec0.dylib")
        let error = LoadableExtensionError.libraryNotLoaded(item, detail: "slice is not valid mach-o file")

        guard case .actionRequired(let info, let action) = ConnectionFailureClassifier.outcome(for: error) else {
            Issue.record("Expected an action to be offered")
            return
        }
        #expect(action == .editConnection)
        #expect(info.message.contains("vec0.dylib"))
        #expect(info.failureReason == "slice is not valid mach-o file")
        #expect(ConnectionFailureClassifier.recoveryAction(for: error, canEditConnection: false) == nil)
    }

    @Test("Extensions nobody approved are a failure whose retry asks, not an edit")
    func unapprovedExtensionsRetry() {
        let error = LoadableExtensionApprovalError.notApproved([LoadableExtension(path: "/x/vec0.dylib")])
        guard case .failed(let info) = ConnectionFailureClassifier.outcome(for: error) else {
            Issue.record("Expected a plain failure")
            return
        }
        #expect(info.failureReason == "/x/vec0.dylib")
    }

    @Test("An unrelated Cocoa error is not a cancel")
    func otherCocoaErrorIsNotCancelled() {
        let error = NSError(domain: NSCocoaErrorDomain, code: NSFileNoSuchFileError)

        #expect(!ConnectionFailureClassifier.isUserCancelled(error))
    }

    @Test("Each driver failure offers the fix that matches its cause")
    func driverFailuresMapToTheirFix() {
        let cases: [(PluginError, ConnectionRecoveryAction)] = [
            (.pluginNotInstalled("MongoDB"), .installPlugin),
            (.pluginLoadFailed(pluginId: "com.example.driver", pluginName: "Example", reason: "bad signature"),
             .openPluginSettings(pluginId: "com.example.driver")),
            (.pluginUpdateUnavailable(reason: "No compatible build"), .openPluginSettings(pluginId: nil)),
            (.unknownDatabaseType("MicrosoftSQLServer"), .editConnection)
        ]

        for (error, action) in cases {
            let outcome = ConnectionFailureClassifier.outcome(for: error)
            #expect(outcome == .actionRequired(ConnectionFailureClassifier.info(for: error), action))
        }
    }

    @Test("An unrecognized database type is never sent to install a plugin")
    func unknownTypeNeverOffersInstall() {
        let action = ConnectionFailureClassifier.recoveryAction(for: PluginError.unknownDatabaseType("MicrosoftSQLServer"))

        #expect(action == .editConnection)
        #expect(action != .installPlugin)
    }

    @Test("A connection that cannot be edited is not offered Edit Connection")
    func uneditableConnectionGetsNoEditAction() {
        let error = PluginError.unknownDatabaseType("MicrosoftSQLServer")

        #expect(ConnectionFailureClassifier.recoveryAction(for: error, canEditConnection: false) == nil)
        #expect(
            ConnectionFailureClassifier.outcome(for: error, canEditConnection: false)
                == .failed(ConnectionFailureClassifier.info(for: error))
        )
    }

    @Test("A failed plugin install names its reason in the message every surface shows")
    func failedInstallMessageCarriesItsReason() {
        let error = PluginError.pluginInstallFailed(databaseType: "SQL Server", reason: "The registry is unreachable.")

        #expect(error.localizedDescription.contains("The registry is unreachable."))
        #expect(error.localizedDescription.contains("SQL Server"))
    }

    @Test("A failed plugin install is retried by connecting again, not by a separate fix")
    func failedInstallIsAPlainFailure() {
        let error = PluginError.pluginInstallFailed(databaseType: "SQL Server", reason: "offline")

        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == nil)
        #expect(ConnectionFailureClassifier.outcome(for: error) == .failed(ConnectionFailureClassifier.info(for: error)))
    }

    @Test("A driver failure carries its reason and what to do about it")
    func driverFailureCarriesReasonAndSuggestion() {
        let info = ConnectionFailureClassifier.info(
            for: PluginError.pluginLoadFailed(pluginId: nil, pluginName: "Example", reason: "bad signature")
        )

        #expect(info.message.contains("Example"))
        #expect(info.failureReason == "bad signature")
        #expect(info.recoverySuggestion?.isEmpty == false)
    }

    @Test("A failure keeps its description, reason and recovery suggestion")
    func failurePreservesAllThreeStrings() {
        let error = NSError(
            domain: "com.TablePro.test",
            code: 61,
            userInfo: [
                NSLocalizedDescriptionKey: "Could not connect to PostgreSQL at localhost:5432.",
                NSLocalizedFailureReasonErrorKey: "The server refused the connection.",
                NSLocalizedRecoverySuggestionErrorKey: "Make sure the database server is running, then try again."
            ]
        )

        let info = ConnectionFailureClassifier.info(for: error)

        #expect(info.message == "Could not connect to PostgreSQL at localhost:5432.")
        #expect(info.failureReason == "The server refused the connection.")
        #expect(info.recoverySuggestion == "Make sure the database server is running, then try again.")
    }

    @Test("A failure without extra keys still carries a message")
    func failureWithoutExtrasStillHasMessage() {
        let error = NSError(
            domain: "com.TablePro.test",
            code: 1,
            userInfo: [NSLocalizedDescriptionKey: "Connection refused."]
        )

        let info = ConnectionFailureClassifier.info(for: error)

        #expect(info.message == "Connection refused.")
        #expect(info.failureReason == nil)
        #expect(info.recoverySuggestion == nil)
    }

    @Test("A TLS failure is formatted the same way the rest of the app formats it")
    func tlsFailureUsesSharedFormatting() {
        let error = SSLHandshakeError.untrustedCertificate(serverMessage: "self signed certificate")

        let info = ConnectionFailureClassifier.info(for: error)

        #expect(info.message == SSLHandshakeError.formatted(error))
        #expect(info.message.contains("self signed certificate"))
    }

    @Test(
        "A TLS failure only a settings change can fix stops the reconnect with its reason",
        arguments: TLSFailureFixtures.configurationFailures
    )
    func configurationTLSFailureStopsReconnecting(error: SSLHandshakeError) {
        #expect(
            ConnectionFailureClassifier.reconnectVerdict(for: error)
                == .stop(ConnectionFailureClassifier.info(for: error))
        )
    }

    @Test(
        "A certificate failure keeps the reconnect going and carries its reason",
        arguments: TLSFailureFixtures.certificateFailures
    )
    func certificateFailureKeepsRetryingWithItsReason(error: SSLHandshakeError) {
        #expect(
            ConnectionFailureClassifier.reconnectVerdict(for: error)
                == .retry(ConnectionFailureClassifier.info(for: error))
        )
    }

    @Test(
        "A TLS failure a server restart also produces keeps the reconnect going with no reason of its own",
        arguments: TLSFailureFixtures.transientFailures
    )
    func transientTLSFailureKeepsRetrying(error: SSLHandshakeError) {
        #expect(ConnectionFailureClassifier.reconnectVerdict(for: error) == .retry(nil))
    }

    @Test("A TLS failure never leaks credentials from the server message")
    func tlsFailureRedactsCredentials() {
        let error = SSLHandshakeError.untrustedCertificate(
            serverMessage: "failed for postgres://admin:hunter2@db.example.com/app"
        )

        let info = ConnectionFailureClassifier.info(for: error)

        #expect(!info.message.contains("hunter2"))
    }

    @Test("A Local Network refusal names the permission and the host, and keeps the driver's words for Copy Details")
    func localNetworkRefusalOffersSystemSettings() {
        let driverError = NSError(
            domain: "com.TablePro.test",
            code: Int(EHOSTUNREACH),
            userInfo: [NSLocalizedDescriptionKey: "could not connect to server: No route to host"]
        )
        let error = LocalNetworkAccessError(
            hop: LocalNetworkHop(role: .sshServer, host: "192.168.1.9"),
            underlying: driverError
        )

        guard case .actionRequired(let info, let action) = ConnectionFailureClassifier.outcome(for: error) else {
            Issue.record("Expected the pane to offer a fix")
            return
        }
        #expect(action == .openLocalNetworkSettings)
        #expect(info.title == String(localized: "Local Network Access Required"))
        #expect(info.message.contains("192.168.1.9"))
        #expect(info.recoverySuggestion?.contains("Local Network") == true)
        #expect(!info.lines.contains { $0.contains("No route to host") })
        #expect(info.details == "could not connect to server: No route to host")
    }
}
