//
//  ConnectionRecoveryBarTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProTestSupport
import Testing

@MainActor
struct ConnectionRecoveryBarTests {
    @Test("The bar names the connection, the attempt and the cap")
    func barNamesTheAttempt() {
        let content = ConnectionRecoveryBarContent(
            connectionName: "Production",
            progress: ConnectionRecoveryProgress(attempt: 3, cause: "The SSH tunnel closed.")
        )

        #expect(content.title == "Reconnecting to Production (3 of 10)")
        #expect(content.cause == "The SSH tunnel closed.")
        #expect(content.accessibilityLabel == "Reconnecting to Production (3 of 10), The SSH tunnel closed.")
    }

    @Test("A reconnect with no named cause shows the attempt alone")
    func noCauseShowsTheAttemptAlone() {
        for cause in [nil, ""] as [String?] {
            let content = ConnectionRecoveryBarContent(
                connectionName: "Production",
                progress: ConnectionRecoveryProgress(attempt: 1, maxAttempts: 4, cause: cause)
            )
            #expect(content.title == "Reconnecting to Production (1 of 4)")
            #expect(content.cause == nil)
            #expect(content.accessibilityLabel == content.title)
        }
    }

    // A session change reaches views through connectionStatusChanged, not objectWillChange, so the notice reads the
    // redial into its target; reading the session in the view left an empty accessory while the loop redialed.
    @Test("The connection notices follow the session's redial")
    func noticesFollowTheRedial() {
        let connection = TestFixtures.makeConnection(name: "Production")
        let manager = DatabaseManager()
        var session = ConnectionSession(connection: connection, driver: MockDatabaseDriver(connection: connection))
        session.recovery = ConnectionRecoveryProgress(attempt: 2, cause: nil)
        manager.setSession(session, for: connection.id)
        let controller = ConnectionNoticesController()
        controller.manager = manager
        var shown: [Bool] = []
        controller.onVisibilityChange = { shown.append($0) }
        controller.target.connectionId = connection.id

        controller.refreshVisibility()
        #expect(controller.target.recovery?.title == "Reconnecting to Production (2 of 10)")
        #expect(shown.last == true)

        session.recovery = nil
        manager.setSession(session, for: connection.id)
        controller.refreshVisibility()
        #expect(controller.target.recovery == nil)
        #expect(shown.last == false)
    }

    @Test("Maintenance in the background keeps the connection's notices up")
    func noticesShowBackgroundMaintenance() async {
        let connection = TestFixtures.makeConnection(name: "Production")
        let manager = DatabaseManager()
        manager.setSession(
            ConnectionSession(connection: connection, driver: MockDatabaseDriver(connection: connection)),
            for: connection.id
        )
        let runs = MaintenanceRuns { _ in }
        #expect(!ConnectionNoticesController.hasNotices(for: connection.id, in: manager, maintenanceRuns: runs))

        let gate = AsyncGate()
        let run = MaintenanceRun { _ in
            await gate.wait()
            return .succeeded(note: nil, duration: .zero)
        }
        let task = Task { await run.run(options: [:]) }
        await gate.arrived(1)
        runs.continueInBackground(run, connectionId: connection.id, connectionName: connection.name, databaseName: nil)

        #expect(ConnectionNoticesController.hasNotices(for: connection.id, in: manager, maintenanceRuns: runs))
        await gate.open()
        await task.value
        runs.dismiss(run)
        #expect(!ConnectionNoticesController.hasNotices(for: connection.id, in: manager, maintenanceRuns: runs))
    }

    /// The pane drew a plug for a lost session while the rail drew the failed-connect triangle in
    /// red for the same state; both now take the presentation's shapes.
    @Test("The unavailable pane draws the presentation's shapes in outline")
    func paneSymbolsMatchThePresentation() throws {
        let info = ConnectionFailureInfo(message: "refused")
        let lost = try #require(ConnectionStatusPresentation(.lost(cause: nil)).symbol?.systemName)
        let failed = try #require(ConnectionStatusPresentation(.failed(cause: nil)).symbol?.systemName)

        #expect(ConnectionUnavailableView.symbolName(for: .disconnected(nil)) == "bolt.slash")
        #expect(ConnectionUnavailableView.symbolName(for: .failed(info)) == "exclamationmark.triangle")
        #expect(lost.hasPrefix("bolt.slash"))
        #expect(failed.hasPrefix("exclamationmark.triangle"))
        #expect(ConnectionUnavailableView.symbolName(for: .notConnected) == nil)
        #expect(ConnectionUnavailableView.symbolName(for: .cancelled) == nil)
    }
}
