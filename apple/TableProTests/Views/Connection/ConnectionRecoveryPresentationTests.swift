import Foundation
@testable import TablePro
import Testing

@MainActor
struct ConnectionRecoveryPresentationTests {
    private static let failure = ConnectionFailureInfo(message: "The plugin could not be loaded.")

    @Test("The pane's button names the fix for each action")
    func primaryTitleNamesTheFix() {
        let expected: [(ConnectionRecoveryAction, String)] = [
            (.installPlugin, String(localized: "Install Plugin…")),
            (.openPluginSettings(pluginId: nil), String(localized: "Open Plugin Settings")),
            (.editConnection, String(localized: "Edit Connection…")),
            (.editSignIn, String(localized: "Edit Connection…")),
            (.openLocalNetworkSettings, String(localized: "Open System Settings"))
        ]

        for (action, title) in expected {
            let reason = ConnectionUnavailableReason.actionRequired(Self.failure, action)
            #expect(ConnectionUnavailableView.primaryActionTitle(for: reason) == title)
        }
    }

    @Test("A plain failure still offers Try Again")
    func plainFailureRetries() {
        #expect(ConnectionUnavailableView.primaryActionTitle(for: .failed(Self.failure)) == String(localized: "Try Again"))
        #expect(!ConnectionUnavailableView.offersRetry(for: .failed(Self.failure)))
    }

    // The server's own words stay the pane's text: only the buttons change for a refused sign-in.
    @Test("A refused sign-in leads with Edit Connection, keeps Try Again and the server's words")
    func refusedSignInPane() {
        let refused = ConnectionFailureInfo(message: "password authentication failed for user \"app\"")
        let reason = ConnectionUnavailableReason.actionRequired(refused, .editSignIn)

        #expect(ConnectionUnavailableView.primaryActionTitle(for: reason) == String(localized: "Edit Connection…"))
        #expect(ConnectionUnavailableView.offersRetry(for: reason))
        #expect(
            ConnectionUnavailableView.headline(for: reason, connectionName: "Shop")
                == String(format: String(localized: "Could not connect to %@"), "Shop")
        )
        #expect(ConnectionUnavailableView.symbolName(for: reason) == "exclamationmark.triangle")
    }

    @Test("A fix made in Settings, or a sign-in typed again, offers a separate retry")
    func onlySettingsOffersRetry() {
        #expect(ConnectionUnavailableView.offersRetry(for: .actionRequired(Self.failure, .openPluginSettings(pluginId: nil))))
        #expect(ConnectionUnavailableView.offersRetry(for: .actionRequired(Self.failure, .openLocalNetworkSettings)))
        #expect(!ConnectionUnavailableView.offersRetry(for: .actionRequired(Self.failure, .installPlugin)))
        #expect(!ConnectionUnavailableView.offersRetry(for: .actionRequired(Self.failure, .editConnection)))
        #expect(ConnectionUnavailableView.offersRetry(for: .actionRequired(Self.failure, .editSignIn)))
    }

    @Test("A failure that names its cause heads the pane with it")
    func namedCauseIsTheHeadline() {
        let named = ConnectionFailureInfo(title: "Local Network Access Required", message: "Cannot reach 192.168.1.9.")

        #expect(
            ConnectionUnavailableView.headline(for: .actionRequired(named, .openLocalNetworkSettings), connectionName: "Prod")
                == "Local Network Access Required"
        )
        #expect(
            ConnectionUnavailableView.headline(for: .failed(Self.failure), connectionName: "Prod")
                == String(format: String(localized: "Could not connect to %@"), "Prod")
        )
    }

    @Test("A lost session says it was lost and offers Reconnect; one the user ended says Disconnected")
    func lostAndDisconnectedRead() {
        #expect(
            ConnectionUnavailableView.headline(for: .disconnected(nil), connectionName: "Prod")
                == String(format: String(localized: "Lost connection to %@"), "Prod")
        )
        #expect(
            ConnectionUnavailableView.headline(for: .disconnectedByUser, connectionName: "Prod")
                == String(format: String(localized: "Disconnected from %@"), "Prod")
        )
        #expect(ConnectionUnavailableView.primaryActionTitle(for: .disconnected(nil)) == String(localized: "Reconnect"))
    }

    @Test("Details carry the headline, the endpoint and the driver's own words; a pane with no failure has none")
    func detailsCarryTheDriverText() throws {
        let connection = TestFixtures.makeConnection()
        let failure = ConnectionFailureInfo(
            message: "The server refused the connection.",
            recoverySuggestion: "Check that it is running.",
            details: "connection to server at \"127.0.0.1\", port 55999 failed: Connection refused"
        )

        let details = try #require(ConnectionUnavailableView.copyableDetails(for: .failed(failure), connection: connection))
        let lines = details.components(separatedBy: "\n")

        #expect(lines.first == ConnectionUnavailableView.headline(for: .failed(failure), connectionName: connection.name))
        #expect(lines.contains(failure.message))
        #expect(lines.contains("Check that it is running."))
        #expect(lines.last == failure.details)
        #expect(ConnectionUnavailableView.copyableDetails(for: .notConnected, connection: connection) == nil)
        #expect(ConnectionUnavailableView.copyableDetails(for: .disconnectedByUser, connection: connection) == nil)
    }

    @Test("Opening plugin settings asks Settings to reveal the plugin the failure names, or the first one to update")
    func openPluginSettingsRevealsThePlugin() {
        let opener = WindowOpener()
        var requests: [SettingsRequest] = []
        opener.setSettingsPresenter { requests.append($0) }
        let connection = TestFixtures.makeConnection()

        ConnectionRecoveryPerformer.perform(.openPluginSettings(pluginId: "com.TablePro.SQLiteDriver"), for: connection, opener: opener)
        ConnectionRecoveryPerformer.perform(.openPluginSettings(pluginId: nil), for: connection, opener: opener)

        #expect(requests == [.revealPlugin("com.TablePro.SQLiteDriver"), .revealPlugin(nil)])
    }

    @Test("Edit Connection opens the editor on its first issue, through the opener it was handed")
    func editConnectionOpensOnTheFirstIssue() {
        let opener = WindowOpener()
        var opened: [(ConnectionFormRequest, ConnectionEditorFacetChoice?)] = []
        opener.setConnectionFormPresenter { opened.append(($0, $1)) }
        let connection = TestFixtures.makeConnection()

        ConnectionRecoveryPerformer.perform(.editConnection, for: connection, opener: opener)

        #expect(opened.count == 1)
        #expect(opened.first?.0 == .edit(connectionId: connection.id))
        #expect(opened.first?.1 == .firstIssue)
    }
}
