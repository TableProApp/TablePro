//
//  ErrorPresentationMappingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProUIModels
import Testing

private struct ServerRefusal: PluginDriverError {
    let pluginErrorMessage: String
    var pluginErrorCode: Int?
    var pluginSqlState: String?
    var pluginErrorDetail: String?
}

private enum LocalFailure: Error {
    case broken
}

@MainActor
struct ErrorPresentationMappingTests {
    private static let title = "Couldn't Load Table Info"

    private func present(_ error: Error, canEditConnection: Bool = true) -> ErrorPresentation? {
        ErrorPresentationMapper.presentation(for: error, title: Self.title, canEditConnection: canEditConnection)
    }

    // MARK: - Cancellation

    @Test("A cancel is not a failure, so nothing is shown")
    func cancelShowsNothing() {
        #expect(present(CancellationError()) == nil)
        #expect(present(NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError)) == nil)
    }

    // MARK: - Driver errors

    @Test("A server's codes go under Details, and its message is shown without them")
    func driverCodesGoUnderDetails() throws {
        let error = ServerRefusal(
            pluginErrorMessage: "relation \"orders\" does not exist",
            pluginErrorCode: 7,
            pluginSqlState: "42P01",
            pluginErrorDetail: "Perhaps you meant \"order\"."
        )
        let presentation = try #require(present(error))

        #expect(presentation.title == Self.title)
        #expect(presentation.message == "relation \"orders\" does not exist")
        let details = try #require(presentation.details)
        #expect(details.contains("SQLSTATE: 42P01"))
        #expect(details.contains("7"))
        #expect(details.contains("Perhaps you meant"))
        #expect(presentation.actions.isEmpty)
    }

    @Test("A refused login offers Edit Connection, unless the connection cannot be edited")
    func refusedLoginOffersEditConnection() throws {
        let error = ServerRefusal(pluginErrorMessage: "password authentication failed", pluginSqlState: "28000")

        #expect(try #require(present(error)).actions == [.editConnection])
        #expect(try #require(present(error, canEditConnection: false)).actions.isEmpty)
    }

    @Test("A driver message with no codes offers no Details")
    func plainDriverMessageHasNoDetails() throws {
        #expect(try #require(present(ServerRefusal(pluginErrorMessage: "server closed the connection"))).details == nil)
    }

    // MARK: - Plugins

    @Test("Each plugin failure offers the fix the connection pane offers")
    func pluginFailuresMatchTheConnectionPane() throws {
        let cases: [(PluginError, [RecoveryAction])] = [
            (.pluginNotInstalled("MongoDB"), [.installPlugin]),
            (.pluginLoadFailed(pluginId: "com.example.driver", pluginName: "Example", reason: "bad signature"),
             [.openPluginSettings(pluginId: "com.example.driver")]),
            (.pluginUpdateUnavailable(reason: "No compatible build"), [.openPluginSettings(pluginId: nil)]),
            (.unknownDatabaseType("MicrosoftSQLServer"), [.editConnection]),
        ]
        for (error, actions) in cases {
            #expect(try #require(present(error)).actions == actions, "\(error)")
        }
        #expect(try #require(present(PluginError.unknownDatabaseType("X"), canEditConnection: false)).actions.isEmpty)
    }

    @Test("Every connection recovery action has the same name as a recovery action")
    func connectionActionsKeepTheirTitles() {
        let actions: [ConnectionRecoveryAction] = [
            .installPlugin, .openPluginSettings(pluginId: "a"), .editConnection, .editSignIn, .openLocalNetworkSettings,
        ]
        for action in actions {
            #expect(RecoveryAction(action).title == action.title)
        }
    }

    // MARK: - Network and TLS

    @Test("A Local Network refusal is titled by its cause and opens System Settings")
    func localNetworkRefusal() throws {
        let error = LocalNetworkAccessError(
            hop: LocalNetworkHop(role: .database, host: "192.168.1.20"),
            underlying: LocalFailure.broken
        )
        let presentation = try #require(present(error))

        #expect(presentation.title == String(localized: "Local Network Access Required"))
        #expect(presentation.actions == [.openLocalNetworkSettings])
        #expect(presentation.recoverySuggestion != nil)
    }

    @Test("A TLS failure is fixed in the connection's settings")
    func tlsFailureEditsTheConnection() throws {
        let error = SSLHandshakeError.untrustedCertificate(serverMessage: "self-signed certificate")

        #expect(try #require(present(error)).actions == [.editConnection])
        #expect(try #require(present(error, canEditConnection: false)).actions.isEmpty)
    }

    @Test("A Foundation network error keeps its domain and code under Details")
    func urlErrorCodeGoesUnderDetails() throws {
        let presentation = try #require(present(URLError(.notConnectedToInternet)))

        #expect(presentation.details == "\(NSURLErrorDomain) \(URLError.Code.notConnectedToInternet.rawValue)")
    }

    @Test("A Swift error has no domain or code to show")
    func swiftErrorHasNoRawCode() throws {
        #expect(try #require(present(LocalFailure.broken)).details == nil)
        #expect(ErrorPresentationMapper.rawCode(of: LocalFailure.broken) == nil)
    }

    // MARK: - Files

    @Test("A missing database file offers Edit Connection and Show in Finder")
    func missingDatabaseFile() throws {
        let path = "/Users/someone/Documents/shop.sqlite"
        let finder = RecoveryAction.showInFinder(URL(fileURLWithPath: path))

        #expect(try #require(present(DatabaseError.fileNotFound(path))).actions == [.editConnection, finder])
        #expect(try #require(present(DatabaseError.fileNotFound(path), canEditConnection: false)).actions == [finder])
    }

    @Test("Wrong credentials offer Edit Connection; a failed query offers nothing")
    func databaseErrors() throws {
        #expect(try #require(present(DatabaseError.invalidCredentials)).actions == [.editConnection])
        #expect(try #require(present(DatabaseError.queryFailed("syntax error"))).actions.isEmpty)
        #expect(try #require(present(DatabaseError.queryFailed("syntax error"))).message == "syntax error")
    }

    @Test("A file an export could not write is shown in Finder")
    func exportWriteFailure() throws {
        let path = "/Users/someone/Desktop/orders.csv"

        #expect(
            try #require(present(ExportError.fileWriteFailed(path))).actions
                == [.showInFinder(URL(fileURLWithPath: path))]
        )
    }

    @Test("A Cocoa file error shows its file in Finder and its code under Details")
    func cocoaFileError() throws {
        let path = "/Users/someone/Desktop/locked.csv"
        let error = NSError(
            domain: NSCocoaErrorDomain,
            code: NSFileWriteNoPermissionError,
            userInfo: [NSFilePathErrorKey: path]
        )
        let presentation = try #require(present(error))

        #expect(presentation.actions == [.showInFinder(URL(fileURLWithPath: path))])
        #expect(presentation.details?.contains("\(NSCocoaErrorDomain) \(NSFileWriteNoPermissionError)") == true)
    }

    @Test("A Cocoa error that is not about a file offers no Finder action")
    func nonFileCocoaError() throws {
        let error = NSError(domain: NSCocoaErrorDomain, code: NSPropertyListReadCorruptError)

        #expect(try #require(present(error)).actions.isEmpty)
    }

    // MARK: - Show in Finder

    @Test("Show in Finder selects a file that exists")
    func revealsAnExistingFile() {
        let url = URL(fileURLWithPath: "/Users/someone/Desktop/orders.csv")
        let target = RecoveryActionPerformer.revealTarget(for: url) { _ in true }

        guard case .select(let file) = target else {
            Issue.record("Expected the file to be selected, got \(String(describing: target))")
            return
        }
        #expect(file.path == url.path)
    }

    @Test("Show in Finder opens the nearest folder that still exists when the file is gone")
    func revealsTheNearestFolder() {
        let url = URL(fileURLWithPath: "/Users/someone/Desktop/gone/orders.csv")
        let target = RecoveryActionPerformer.revealTarget(for: url) { $0.path == "/Users/someone/Desktop" }

        guard case .open(let folder) = target else {
            Issue.record("Expected the folder to open, got \(String(describing: target))")
            return
        }
        #expect(folder.path == "/Users/someone/Desktop")
    }

    @Test("Show in Finder does nothing when no folder on the path exists")
    func revealsNothingWithoutAFolder() {
        #expect(RecoveryActionPerformer.revealTarget(for: URL(fileURLWithPath: "/nowhere/file")) { _ in false } == nil)
    }
}
