//
//  ConnectionVerificationTests.swift
//  TableProTests
//
//  With the health check turned down or off, nothing polls, so `ConnectionSession.liveness` has no
//  writer but the initial connect. `verifyBeforeUse` is the second writer that keeps the app
//  honest: it checks a connection nobody has heard from in a while at the moment someone reaches
//  for it, and reconnects if it has gone (#2700).
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

@Suite("Connection verification before use", .serialized)
@MainActor
struct ConnectionVerificationTests {
    private func makeSession(
        driver: MockDatabaseDriver,
        typeId: String = FakeMSSQLPlugin.databaseTypeId
    ) -> DatabaseConnection {
        FakeMSSQLPluginRegistration.registerIfNeeded()
        var connection = TestFixtures.makeConnection(name: "Prod")
        connection.type = DatabaseType(rawValue: typeId)
        var session = ConnectionSession(connection: connection)
        session.status = .connected
        session.driver = driver
        DatabaseManager.shared.injectSession(session, for: connection.id)
        return connection
    }

    private func cleanUp(_ connectionId: UUID) async {
        FakeMSSQLPlugin.clearConnectFailure(for: connectionId)
        await DatabaseManager.shared.stopHealthMonitor(for: connectionId)
        DatabaseManager.shared.removeSession(for: connectionId)
        await SchemaService.shared.invalidate(connectionId: connectionId)
    }

    @Test("a connection that answered recently is not asked again")
    func freshConnectionIsNotPinged() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 0)
        await cleanUp(connection.id)
    }

    @Test("a driver that reported a lost connection is checked even though it answered recently")
    func lostDriverIgnoresTheFreshStamp() async {
        let driver = MockDatabaseDriver()
        driver.hasLostConnection = true
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 1)
        await cleanUp(connection.id)
    }

    @Test("a connection that has been silent too long is checked once")
    func staleConnectionIsPingedOnce() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 1)
        await cleanUp(connection.id)
    }

    @Test("a successful check makes the connection fresh again, so the next use is free")
    func aSuccessfulCheckRefreshesTheAnswer() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)
        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 1)
        await cleanUp(connection.id)
    }

    @Test("a successful check leaves the session live")
    func aSuccessfulCheckMarksTheSessionLive() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(DatabaseManager.shared.activeSessions[connection.id]?.liveness == .live)
        await cleanUp(connection.id)
    }

    @Test("a query already running on the driver is a better answer than a ping")
    func aQueryInFlightSkipsTheCheck() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        _ = try? await DatabaseManager.shared.trackOperation(sessionId: connection.id) {
            await DatabaseManager.shared.verifyBeforeUse(connection.id)
        }

        #expect(driver.pingCallCount == 0)
        await cleanUp(connection.id)
    }

    @Test("a session that is already unreachable is left to its own reconnect")
    func unreachableSessionIsNotChecked() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)
        DatabaseManager.shared.markSessionUnreachable(
            connection.id,
            startedWith: driver,
            info: ConnectionFailureInfo(message: "gone")
        )

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 0)
        await cleanUp(connection.id)
    }

    @Test("several callers reaching for one connection at once check it once between them")
    func concurrentCallersCollapseIntoOneCheck() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        let connectionId = connection.id
        let callers = (0 ..< 8).map { _ in
            Task { @MainActor in await DatabaseManager.shared.verifyBeforeUse(connectionId) }
        }
        for caller in callers {
            await caller.value
        }

        #expect(driver.pingCallCount == 1)
        await cleanUp(connection.id)
    }

    @Test("waking from sleep makes every connection worth asking about again")
    func wakeInvalidatesEveryAnswer() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)
        #expect(driver.pingCallCount == 0)

        DatabaseManager.shared.forgetAllVerifications()
        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 1)
        await cleanUp(connection.id)
    }

    @Test("an engine that opts out of health checks is not checked before use either")
    func optedOutEngineIsNotChecked() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver, typeId: DatabaseType.sqlite.rawValue)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 0)
        await cleanUp(connection.id)
    }

    @Test("an engine that opts out of health checks is still checked once its driver reports the connection lost")
    func optedOutEngineWithALostDriverIsChecked() async {
        let driver = MockDatabaseDriver()
        driver.hasLostConnection = true
        let connection = makeSession(driver: driver, typeId: DatabaseType.sqlite.rawValue)
        DatabaseManager.shared.markSessionVerified(connection.id)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 1)
        await cleanUp(connection.id)
    }

    @Test("a check that fails reconnects the connection")
    func aFailedCheckReconnects() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        driver.pingError = DatabaseError.notConnected
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(driver.pingCallCount == 1)
        #expect(DatabaseManager.shared.activeSessions[connection.id]?.driver !== driver)
        #expect(DatabaseManager.shared.activeSessions[connection.id]?.liveness == .live)
        await cleanUp(connection.id)
    }

    // The type has no driver plugin registered, so the reconnect fails on its first step with no network.
    @Test("a check that fails and cannot reconnect at once leaves the session to the reconnect loop")
    func aFailedRecoveryHandsTheSessionToTheLoop() async {
        Self.registerUnreachableTypeIfNeeded()
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver, typeId: Self.unreachableTypeId)
        driver.pingError = DatabaseError.notConnected
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        let session = DatabaseManager.shared.activeSessions[connection.id]
        #expect(session?.liveness == .recovering)
        #expect(session?.recovery?.attempt == 2)
        #expect(session?.driver === driver)
        #expect(DatabaseManager.shared.recoveryLoops[connection.id] != nil)
        await cleanUp(connection.id)
    }

    @Test("a check that cannot reconnect past a certificate problem names that problem")
    func aCertificateFailureIsTheReasonShown() async {
        let error = SSLHandshakeError.hostnameMismatch(serverMessage: "certificate is not valid for db.example.com")
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        FakeMSSQLPlugin.failConnect(for: connection.id, with: error)
        driver.pingError = DatabaseError.notConnected
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        let session = DatabaseManager.shared.activeSessions[connection.id]
        #expect(session?.liveness == .recovering)
        #expect(session?.recovery?.cause == ConnectionFailureClassifier.info(for: error).message)
        await cleanUp(connection.id)
    }

    @Test("a check whose reconnect stopped on a TLS setting keeps the reason the reconnect gave")
    func aStoppedReconnectKeepsItsReason() async {
        let error = SSLHandshakeError.serverRequiresPlaintext(serverMessage: "server does not support SSL")
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        FakeMSSQLPlugin.failConnect(for: connection.id, with: error)
        driver.pingError = DatabaseError.notConnected
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        let expected = ConnectionFailureClassifier.info(for: error)
        let session = DatabaseManager.shared.activeSessions[connection.id]
        #expect(session?.liveness == .unreachable(expected))
        #expect(session?.status == .error(expected.message))
        await cleanUp(connection.id)
    }

    private static let unreachableTypeId = "VerificationReconnectFake"

    private static func registerUnreachableTypeIfNeeded() {
        guard PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: unreachableTypeId) == nil else { return }
        let snapshot = PluginMetadataSnapshot(
            displayName: unreachableTypeId, iconName: "cylinder", defaultPort: 1_234,
            requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
            isDownloadable: false, primaryUrlScheme: "verificationreconnectfake", parameterStyle: .questionMark,
            navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
            supportsHealthMonitor: true, urlSchemes: ["verificationreconnectfake"], postConnectActions: [],
            brandColorHex: "#000000", queryLanguageName: "SQL", editorLanguage: .sql,
            connectionMode: .network, supportsDatabaseSwitching: true,
            capabilities: .defaults, schema: .defaults, editor: .defaults, connection: .defaults
        )
        PluginMetadataRegistry.shared.register(snapshot: snapshot, forTypeId: unreachableTypeId)
    }

    @Test("a late answer about a driver that has been replaced is discarded")
    func aLateAnswerAboutAReplacedDriverIsDiscarded() async throws {
        let slow = MockDatabaseDriver()
        let ping = AsyncGate()
        slow.pingGate = ping
        slow.pingError = DatabaseError.notConnected
        let connection = makeSession(driver: slow)
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        let connectionId = connection.id
        let check = Task { @MainActor in await DatabaseManager.shared.verifyBeforeUse(connectionId) }
        try await waitUntil { slow.pingCallCount == 1 }
        let replacement = MockDatabaseDriver()
        DatabaseManager.shared.updateSession(connectionId) { $0.driver = replacement }
        await ping.open()
        await check.value

        #expect(slow.pingCallCount == 1)
        #expect(DatabaseManager.shared.activeSessions[connectionId]?.driver === replacement)
        #expect(DatabaseManager.shared.activeSessions[connectionId]?.liveness == .live)
        await cleanUp(connectionId)
    }

    @Test("a connection whose check failed and could not recover is not usable")
    func aFailedRecoveryLeavesTheConnectionUnusable() async {
        Self.registerUnreachableTypeIfNeeded()
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver, typeId: Self.unreachableTypeId)
        driver.pingError = DatabaseError.notConnected
        DatabaseManager.shared.markSessionVerified(connection.id, at: .distantPast)

        await DatabaseManager.shared.verifyBeforeUse(connection.id)

        #expect(!DatabaseManager.shared.isUsable(connection.id))
        await cleanUp(connection.id)
    }

    @Test("a working connection is usable, and one recovering without a loop still is")
    func aWorkingConnectionIsUsable() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)

        #expect(DatabaseManager.shared.isUsable(connection.id))

        DatabaseManager.shared.markSessionRecovering(connection.id)
        #expect(DatabaseManager.shared.isUsable(connection.id), "A blip that is repairing itself is not a failure")

        await cleanUp(connection.id)
    }

    @Test("ending a session forgets when it last answered")
    func removingASessionForgetsItsAnswer() async {
        let driver = MockDatabaseDriver()
        let connection = makeSession(driver: driver)
        DatabaseManager.shared.markSessionVerified(connection.id)

        await cleanUp(connection.id)

        #expect(DatabaseManager.shared.lastVerifiedAt[connection.id] == nil)
    }
}

extension GlobalStateSuites {
    @Suite("Health monitor scheduling")
    @MainActor
    struct HealthMonitorSchedulingTests {
        private static let neonHost = "ep-cool-darkness-123456.us-east-2.aws.neon.tech"

        private func makeSession(
            host: String = "db.example.com",
            driver: MockDatabaseDriver = MockDatabaseDriver()
        ) -> DatabaseConnection {
            FakeMSSQLPluginRegistration.registerIfNeeded()
            var connection = TestFixtures.makeConnection(name: "Prod")
            connection.type = DatabaseType(rawValue: FakeMSSQLPlugin.databaseTypeId)
            connection.host = host
            var session = ConnectionSession(connection: connection)
            session.status = .connected
            session.driver = driver
            DatabaseManager.shared.injectSession(session, for: connection.id)
            return connection
        }

        private func withHealthCheck(_ setting: ConnectionHealthCheck, _ body: () async -> Void) async {
            let previous = AppSettingsManager.shared.general.connectionHealthCheck
            AppSettingsManager.shared.general.connectionHealthCheck = setting
            await body()
            AppSettingsManager.shared.general.connectionHealthCheck = previous
        }

        @Test("on demand starts no monitor at all")
        func onDemandStartsNoMonitor() async {
            let connection = makeSession()
            defer { DatabaseManager.shared.removeSession(for: connection.id) }

            await withHealthCheck(.onDemand) {
                await DatabaseManager.shared.startHealthMonitor(for: connection.id)
            }

            #expect(DatabaseManager.shared.healthMonitors[connection.id] == nil)
            await DatabaseManager.shared.stopHealthMonitor(for: connection.id)
        }

        @Test("automatic starts no monitor for a server that suspends when idle, and a chosen interval does")
        func automaticLeavesASuspendingServerAlone() async {
            let neon = makeSession(host: Self.neonHost)
            let other = makeSession()
            defer {
                DatabaseManager.shared.removeSession(for: neon.id)
                DatabaseManager.shared.removeSession(for: other.id)
            }

            await withHealthCheck(.automatic) {
                await DatabaseManager.shared.startHealthMonitor(for: neon.id)
                await DatabaseManager.shared.startHealthMonitor(for: other.id)
            }
            #expect(DatabaseManager.shared.healthMonitors[neon.id] == nil)
            #expect(DatabaseManager.shared.healthMonitors[other.id] != nil)

            await withHealthCheck(.every30Seconds) {
                await DatabaseManager.shared.startHealthMonitor(for: neon.id)
            }
            #expect(DatabaseManager.shared.healthMonitors[neon.id] != nil)

            await DatabaseManager.shared.stopHealthMonitor(for: neon.id)
            await DatabaseManager.shared.stopHealthMonitor(for: other.id)
        }

        @Test("waking the Mac asks nothing of a server that suspends until its next use")
        func wakeLeavesASuspendingServerAlone() async {
            let neonDriver = MockDatabaseDriver()
            let otherDriver = MockDatabaseDriver()
            let neon = makeSession(host: Self.neonHost, driver: neonDriver)
            let other = makeSession(driver: otherDriver)
            defer {
                DatabaseManager.shared.removeSession(for: neon.id)
                DatabaseManager.shared.removeSession(for: other.id)
            }

            await withHealthCheck(.automatic) {
                DatabaseManager.shared.forgetAllVerifications()
                await DatabaseManager.shared.verifyLiveSessions()
            }
            #expect(neonDriver.pingCallCount == 0)
            #expect(otherDriver.pingCallCount == 1)

            await DatabaseManager.shared.verifyBeforeUse(neon.id)
            #expect(neonDriver.pingCallCount == 1)
        }

        @Test("a server that suspended after a minute is checked before the next use")
        func aSuspendingServerIsAskedAgainAfterAMinute() async {
            let neonDriver = MockDatabaseDriver()
            let otherDriver = MockDatabaseDriver()
            let neon = makeSession(host: Self.neonHost, driver: neonDriver)
            let other = makeSession(driver: otherDriver)
            defer {
                DatabaseManager.shared.removeSession(for: neon.id)
                DatabaseManager.shared.removeSession(for: other.id)
            }

            for id in [neon.id, other.id] {
                DatabaseManager.shared.markSessionVerified(id, at: Date(timeIntervalSinceNow: -61))
                await DatabaseManager.shared.verifyBeforeUse(id)
            }

            #expect(neonDriver.pingCallCount == 1)
            #expect(otherDriver.pingCallCount == 0)
        }

        @Test("a polling setting starts a monitor")
        func aPollingSettingStartsAMonitor() async {
            let connection = makeSession()
            defer { DatabaseManager.shared.removeSession(for: connection.id) }

            await withHealthCheck(.every15Minutes) {
                await DatabaseManager.shared.startHealthMonitor(for: connection.id)
            }

            #expect(DatabaseManager.shared.healthMonitors[connection.id] != nil)
            await DatabaseManager.shared.stopHealthMonitor(for: connection.id)
        }

        @Test("health checks never ping while a tracked operation is running")
        func trackedOperationSuppressesPingRegardlessOfAge() async {
            FakeMSSQLPluginRegistration.registerIfNeeded()
            var connection = TestFixtures.makeConnection(name: "Prod")
            connection.type = DatabaseType(rawValue: FakeMSSQLPlugin.databaseTypeId)
            let driver = MockDatabaseDriver(connection: connection)
            var session = ConnectionSession(connection: connection, driver: driver)
            session.status = .connected
            DatabaseManager.shared.injectSession(session, for: connection.id)

            await withHealthCheck(.every15Minutes) {
                await DatabaseManager.shared.startHealthMonitor(for: connection.id)
            }
            let monitor = DatabaseManager.shared.healthMonitors[connection.id]
            DatabaseManager.shared.queriesInFlight[connection.id] = 1
            DatabaseManager.shared.queryStartTimes[connection.id] = .distantPast

            await monitor?.performHealthCheck()
            #expect(driver.pingCallCount == 0)

            DatabaseManager.shared.queriesInFlight.removeValue(forKey: connection.id)
            DatabaseManager.shared.queryStartTimes.removeValue(forKey: connection.id)
            await monitor?.performHealthCheck()
            #expect(driver.pingCallCount == 1)

            await DatabaseManager.shared.stopHealthMonitor(for: connection.id)
            DatabaseManager.shared.removeSession(for: connection.id)
        }

        @Test("turning the check off stops the monitor an open connection already has")
        func switchingToOnDemandStopsALiveMonitor() async {
            let connection = makeSession()
            defer { DatabaseManager.shared.removeSession(for: connection.id) }

            await withHealthCheck(.every30Seconds) {
                await DatabaseManager.shared.startHealthMonitor(for: connection.id)
            }
            #expect(DatabaseManager.shared.healthMonitors[connection.id] != nil)

            await withHealthCheck(.onDemand) {
                await DatabaseManager.shared.startHealthMonitor(for: connection.id)
            }

            #expect(DatabaseManager.shared.healthMonitors[connection.id] == nil)
            await DatabaseManager.shared.stopHealthMonitor(for: connection.id)
        }
    }
}
