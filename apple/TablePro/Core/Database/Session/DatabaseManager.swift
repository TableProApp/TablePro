//
//  DatabaseManager.swift
//  TablePro
//
//  Created by Ngo Quoc Dat on 16/12/25.
//

import Combine
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

/// Manages database connections and active drivers
@MainActor
final class DatabaseManager: ObservableObject {
    static let shared = DatabaseManager()
    nonisolated internal static let logger = Logger(subsystem: "com.TablePro", category: "DatabaseManager")

    internal let connectionStorage: ConnectionStorage
    internal let appSettingsStorage: AppSettingsStorage
    internal let pluginManager: PluginManager
    internal let aiAccessApprovals: AIAccessApprovals
    internal let preConnectScriptConsent: PreConnectScriptConsent
    internal let envVarReferenceConsent: EnvVarReferenceConsent
    internal let localCredentialConsent: LocalCredentialConsent
    internal let postDisconnectScripts: PostDisconnectScripts
    internal let localNetworkProbe: any LocalNetworkAccessProbing
    internal let cnameResolver: any CNAMEResolving
    internal var historyRecorder: QueryHistoryRecording = QueryHistoryManager.shared

    // Keyed by the credential profile, or by the connection and where it dials: a linked-folder row keeps its id
    // when its file changes a host list, the SSH tunnel or TLS, and a team-library row keeps it for any change.
    internal var promptedPasswords: [PromptedPasswordKey: String] = [:]

    /// All active connection sessions
    internal(set) var activeSessions: [UUID: ConnectionSession] = [:] {
        didSet {
            ServerLexicalFacts.shared.follow(activeSessions, after: oldValue)
            if Set(oldValue.keys) != Set(activeSessions.keys) {
                connectionListVersion &+= 1
            }
            connectionStatusVersion &+= 1
        }
    }

    /// Incremented only when sessions are added or removed (keys change).
    internal(set) var connectionListVersion: Int = 0

    /// Incremented when any session state changes (status, driver, metadata, etc.).
    internal(set) var connectionStatusVersion: Int = 0

    /// Per-connection version counters. Views observe their specific connection's
    /// counter to avoid cross-connection re-renders.
    internal(set) var connectionStatusVersions: [UUID: Int] = [:]

    /// Best-effort "most recently activated" connection. Window focus never re-anchors it,
    /// so it is only valid for UI highlighting (which connection the switcher marks active)
    /// and as a fallback for entry points that have no window of their own, such as a new
    /// contentless window or a file opened from Finder. Never resolve the target of an
    /// operation through it: read the connection id from the window or tab that owns the
    /// operation instead.
    @Published internal var lastActiveSessionId: UUID?

    /// Health monitors for active connections (MySQL/PostgreSQL only)
    internal var healthMonitors: [UUID: ConnectionHealthMonitor] = [:]

    /// Tracks connections with user queries currently in-flight.
    /// The health monitor skips pings while a query is running to avoid
    /// racing on non-thread-safe driver connections.
    internal var queriesInFlight: [UUID: Int] = [:]
    /// Tracks when the first query started for each session (used for staleness detection).
    internal var queryStartTimes: [UUID: Date] = [:]
    /// Connections whose session driver is serving a metadata read the pool would have had to dial for. One at a
    /// time, decided synchronously, so two reads that both find the session idle do not both queue on its gate.
    internal var lentMetadataReads: Set<UUID> = []
    /// Session drivers that ran a statement a person or an agent wrote, which a lent read would follow.
    internal var authoredStatementDrivers: [UUID: [AuthoredStatementDriver]] = [:]

    /// When each connection's server last answered, whether that was the connect itself, a health
    /// check, or a check made because the user was about to use it.
    ///
    /// It lives beside the other per-connection bookkeeping rather than on `ConnectionSession`
    /// because it is not connection state the UI renders, and putting it there would have made it
    /// unwritable in practice: `updateSession` discards a write that leaves
    /// `isContentViewEquivalent` unchanged, which is exactly a timestamp-only write, and going
    /// around that through `setSession` broadcasts a status change nothing happened to.
    internal var lastVerifiedAt: [UUID: Date] = [:]

    /// Collapses concurrent verifications of one connection into a single check, so a window
    /// waking up with several tabs pointed at the same connection asks once. Separate from
    /// `ensureConnectedDedup` because a verification can run while a connect is in flight.
    internal let verificationDedup = OnceTask<UUID, Void>()

    // One reconnect loop per session, owned by DatabaseManager+Recovery.swift.
    internal var recoveryLoops: [UUID: SessionRecoveryLoop] = [:]
    /// The last network path the monitor reported; satisfied until it says otherwise, as in a test host.
    internal var networkPath: NetworkPathSnapshot?
    /// Recovery loops waiting for the network path to come back or change, woken together when it does.
    internal var networkChangeWaiters: [UUID: CheckedContinuation<Void, Error>] = [:]
    internal var networkMonitor: ConnectionNetworkMonitor?
    internal let recoveryClock: any Clock<Duration>

    /// Why a session was torn down, kept past the session entry so a window that only observes
    /// the entry disappearing can still name the cause. Cleared when a fresh attempt begins.
    internal var disconnectReasons: [UUID: ConnectionEndReason] = [:]

    /// Connections the user disconnected on purpose. Kept past the session entry for the same
    /// reason `disconnectReasons` is: the window learns the session went away by watching the
    /// entry disappear, and a deliberate disconnect is not the same event as losing a connection.
    internal var userRequestedDisconnects = Set<UUID>()

    /// Sessions currently being torn down, so a second disconnect cannot run the teardown again and
    /// finish it against a session the user has since reconnected.
    internal var disconnectsInFlight = Set<UUID>()

    /// Installed at launch. Every disconnect writes the connection's tabs to disk through this
    /// before the session entry goes away, because the window can outlive the session.
    internal var tabStatePersister: (any SessionTabStatePersisting)?

    internal var connectionUpdatedCancellable: AnyCancellable?
    internal var healthCheckSettingCancellable: AnyCancellable?
    internal var credentialLeaseCancellable: AnyCancellable?
    /// The tail of the serialized monitor restarts. See `observeHealthCheckSetting`.
    internal var healthMonitorRestart: Task<Void, Never>?

    internal let ensureConnectedDedup = OnceTask<UUID, Void>()

    /// Generation token per connection. A cancelled or superseded attempt keeps running
    /// when its driver blocks in a C call, so every attempt validates its generation
    /// before touching shared session state and discards its driver when it lost.
    internal var connectionAttempts = ConnectionAttemptRegistry()

    // What each connection last dialed, kept through a failed connect so an unattended one cannot follow an SSH profile
    // edit under the window; a disconnect ends it, and the window's own Connect replaces it.
    internal var dialedConnections: [UUID: DatabaseConnection] = [:]

    /// The step each in-flight connect last reported, so a window that joins one already running
    /// can seed itself. `AppEvents.connectionStageChanged` is a `PassthroughSubject`, so it holds
    /// nothing: an observer built after a step was sent could only report the generic fallback,
    /// which is how a connection dialling through an SSH jump host announced itself as "Opening
    /// the connection" for the whole of the tunnel handshake. Written only by the current attempt,
    /// for the same reason every other shared write here is generation-checked.
    internal var connectionStages: [UUID: ConnectionStage] = [:]

    // The startup statements a connection's warning has already named since its connect, so a pool entry or lane
    // opened later names only a failure the window was not told about.
    internal var reportedStartupFailures: [UUID: Set<String>] = [:]

    /// Orders operations that move the shared driver, so two windows cannot interleave
    /// their pins and each run against the other's database.
    internal let sessionDriverGate = SessionDriverGate()

    /// The connections a session keeps on databases it is not browsing. See `SessionLanes`.
    internal let sessionLanes = SessionLanes()

    // Where a pin last moved each session's driver, which the browse cursor does not follow.
    internal var executionPositions: [UUID: ExecutionPosition] = [:]

    /// Which session connections hold a transaction, recorded after every turn on them.
    internal lazy var sessionTransactions = SessionTransactionTracker { [weak self] key, driver in
        self?.isLiveSessionDriver(driver, for: key) ?? false
    }

    // What the user's statements set up on each session connection, read before a reconnect closes one.
    internal lazy var sessionStateLedger = SessionStateLedger { [weak self] key, driver in
        self?.isLiveSessionDriver(driver, for: key) ?? false
    }

    /// The driver each connection's health monitor last pinged, so the reconnect that follows a
    /// failed ping acts only on that driver and never on one a database switch put in its place.
    /// Held, not just identified: a closed driver that was freed would hand its address, and with it
    /// the fence, to the next driver allocated.
    internal var monitorPingedDrivers: [UUID: DatabaseDriver] = [:]

    internal func notePinged(_ driver: DatabaseDriver, for connectionId: UUID) {
        monitorPingedDrivers[connectionId] = driver
    }

    internal func pingedDriver(for connectionId: UUID) -> ObjectIdentifier? {
        monitorPingedDrivers[connectionId].map { ObjectIdentifier($0) }
    }

    /// The drivers each connection is currently executing user SQL on, keyed by an
    /// operation token so a finishing operation can only release its own handle. Stop
    /// reaches the right one even when a cross-database tab runs on a pooled connection.
    internal var runningDrivers: [UUID: [UUID: RunningDriver]] = [:]

    /// Session for `lastActiveSessionId`, subject to the same caveats.
    var lastActiveSession: ConnectionSession? {
        guard let sessionId = lastActiveSessionId else { return nil }
        return activeSessions[sessionId]
    }

    /// Resolve the driver for a specific connection (session-scoped, no global state)
    func driver(for connectionId: UUID) -> DatabaseDriver? {
        activeSessions[connectionId]?.driver
    }

    // The browsed driver or one parked for another database: a connection holding the user's transaction and settings.
    func isUserSession(_ driver: DatabaseDriver, for connectionId: UUID) -> Bool {
        activeSessions[connectionId]?.driver === driver || sessionLanes.isParked(driver, for: connectionId)
    }

    /// Resolve a session by explicit connection ID
    func session(for connectionId: UUID) -> ConnectionSession? {
        activeSessions[connectionId]
    }

    /// Where this connection is being browsed. Use it to seed a new tab and to drive
    /// the sidebar. Reading `connection.database` (the saved default) is wrong after Cmd+K.
    /// It is never the target of an operation an existing tab owns: resolve that through
    /// the tab's own `DatabaseScope`.
    func browseDatabaseName(for connection: DatabaseConnection) -> String {
        activeSessions[connection.id]?.resolvedBrowseDatabase ?? connection.database
    }

    internal init(
        connectionStorage: ConnectionStorage = .shared,
        appSettingsStorage: AppSettingsStorage = .shared,
        pluginManager: PluginManager = .shared,
        aiAccessApprovals: AIAccessApprovals = .shared,
        preConnectScriptConsent: PreConnectScriptConsent = PreConnectScriptConsent(),
        envVarReferenceConsent: EnvVarReferenceConsent = EnvVarReferenceConsent(),
        localCredentialConsent: LocalCredentialConsent = LocalCredentialConsent(),
        postDisconnectScripts: PostDisconnectScripts = PostDisconnectScripts(),
        localNetworkProbe: any LocalNetworkAccessProbing = NetworkFrameworkLocalNetworkProbe(),
        cnameResolver: any CNAMEResolving = SystemCNAMEResolver(),
        recoveryClock: any Clock<Duration> = ContinuousClock()
    ) {
        self.connectionStorage = connectionStorage
        self.appSettingsStorage = appSettingsStorage
        self.pluginManager = pluginManager
        self.aiAccessApprovals = aiAccessApprovals
        self.preConnectScriptConsent = preConnectScriptConsent
        self.envVarReferenceConsent = envVarReferenceConsent
        self.localCredentialConsent = localCredentialConsent
        self.postDisconnectScripts = postDisconnectScripts
        self.localNetworkProbe = localNetworkProbe
        self.cnameResolver = cnameResolver
        self.recoveryClock = recoveryClock
        sessionLanes.onClose = { [weak self] connectionId in
            self?.sessionTransactions.prune(connectionId)
            self?.sessionStateLedger.prune(connectionId)
        }
        sessionLanes.recordedState = { [weak self] driver, connectionId in
            self?.sessionStateLedger.state(heldBy: driver, for: connectionId) ?? []
        }
        observeConnectionUpdates()
        observeHealthCheckSetting()
        observeCredentialLeases()
    }
}

internal struct PromptedPasswordKey: Hashable, Sendable {
    let owner: UUID
    let destination: String
    // One profile can serve a connection that takes a token and one that takes a password.
    let kind: ConnectionPasswordKind
}
