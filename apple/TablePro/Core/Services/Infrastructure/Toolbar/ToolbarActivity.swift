//
//  ToolbarActivity.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit

// What the toolbar's centre says about the connection on screen. The rail and the window subtitle name the connection
// itself, so this starts at the database. Its status is the rail's word (`ConnectionStatusPresentation`), "Connected"
// at rest, so an engine with no database or schema part still shows more than Safe Mode.
internal struct ToolbarActivity: Equatable {
    internal enum Status: Equatable {
        case connection(ConnectionDisplayStatus)
        case running(since: ContinuousClock.Instant?)
        // Engines that reconnect to change database (`requiresReconnectForDatabaseSwitch`) dial again under a live window.
        case switchingDatabase(String)
    }

    internal struct Scope: Equatable {
        internal let entityName: String
        internal let name: String
        // Why the switch is off; nil while it can be picked.
        internal var lockReason: String?
    }

    internal let database: Scope?
    internal let schema: Scope?
    internal let status: Status
    internal let safeMode: SafeModeStatus?
    internal var environment: ConnectionEnvironment = .none
    // What the Database menu's connection command does now, so the status button never offers anything else.
    internal var connectionAction: ConnectionStatusAction?

    internal static let empty = ToolbarActivity(
        database: nil,
        schema: nil,
        status: .connection(.notConnected),
        safeMode: nil
    )

    internal var isRunning: Bool {
        if case .running = status { return true }
        return false
    }

    internal var runStartedAt: ContinuousClock.Instant? {
        guard case .running(let since) = status else { return nil }
        return since
    }

    // Shown with the status text at once; a run's spinner waits for `LoadingRevealPolicy` instead.
    internal var showsProgress: Bool {
        switch status {
        case .switchingDatabase: true
        case .connection(let connection): ConnectionStatusPresentation(connection).isBusy
        case .running: false
        }
    }

    // The scopes and Safe Mode answer only while a session is there to act on.
    internal var isLive: Bool {
        switch status {
        case .running, .switchingDatabase, .connection(.connected), .connection(.reconnecting): true
        case .connection: false
        }
    }

    // A run keeps "Connected" until its spinner shows in the word's place (`ToolbarRunReveal`).
    internal var statusTitle: String {
        switch status {
        case .running:
            return ConnectionStatusPresentation(.connected).label
        case .switchingDatabase(let database):
            return String(format: String(localized: "Switching to %@…"), database)
        case .connection(let connection):
            return ConnectionStatusPresentation(connection).label
        }
    }

    // A session that is up, idle or running: the states whose word a revealed run spinner stands in for.
    internal var isUp: Bool {
        switch status {
        case .running, .connection(.connected): true
        case .connection, .switchingDatabase: false
        }
    }

    internal var statusSymbol: String? {
        guard case .connection(let connection) = status else { return nil }
        return ConnectionStatusPresentation(connection).symbol?.systemName
    }

    // Lost, failed and not connected: the status is a button.
    internal var needsConnection: Bool {
        switch status {
        case .connection(.lost), .connection(.failed), .connection(.notConnected): true
        case .connection, .running, .switchingDatabase: false
        }
    }

    // The Database menu's Connect or Reconnect; nil while that command is off.
    internal var statusAction: ConnectionStatusAction? {
        guard needsConnection else { return nil }
        switch connectionAction {
        case .connect?, .reconnect?: return connectionAction
        case .cancel?, nil: return nil
        }
    }

    internal var statusHelp: String? {
        switch status {
        case .running:
            return nil
        case .switchingDatabase:
            return statusTitle
        case .connection(.notConnected):
            return ConnectionStatusPresentation(.notConnected).primaryActionTitle
        case .connection(let connection):
            return ConnectionStatusPresentation(connection).help
        }
    }

    internal static func resolve(
        connection: ConnectionDisplayStatus,
        switchingTo: String? = nil,
        isExecuting: Bool,
        executionStartedAt: ContinuousClock.Instant?,
        switchable: [ContainerSwitchTarget],
        isFileBased: Bool,
        database: Scope?,
        schema: Scope?,
        safeMode: SafeModeStatus?,
        environment: ConnectionEnvironment = .none,
        connectionAction: ConnectionStatusAction? = nil,
        runLocked: [ContainerSwitchTarget] = []
    ) -> ToolbarActivity {
        let status: Status
        if case .connected = connection {
            if let switchingTo, !switchingTo.isEmpty {
                status = .switchingDatabase(switchingTo)
            } else if isExecuting {
                status = .running(since: executionStartedAt)
            } else {
                status = .connection(.connected)
            }
        } else {
            status = .connection(connection)
        }
        let showsSchema = switchable.contains(.schema) && !(schema?.name.isEmpty ?? true)
        return ToolbarActivity(
            database: namesDatabase(switchable: switchable, isFileBased: isFileBased)
                ? locking(database, when: runLocked.contains(.database))
                : nil,
            schema: showsSchema ? locking(schema, when: runLocked.contains(.schema)) : nil,
            status: status,
            safeMode: safeMode,
            environment: environment,
            connectionAction: connectionAction
        )
    }

    // The window subtitle leaves the database to the area wherever the area can show one.
    internal static func namesDatabase(switchable: [ContainerSwitchTarget], isFileBased: Bool) -> Bool {
        !isFileBased && switchable.contains(.database)
    }

    @MainActor
    internal static func namesDatabase(for type: DatabaseType) -> Bool {
        namesDatabase(
            switchable: PluginManager.shared.switchableContainers(for: type),
            isFileBased: PluginManager.shared.connectionMode(for: type) == .fileBased
        )
    }

    private static func locking(_ scope: Scope?, when isLocked: Bool) -> Scope? {
        guard var scope, isLocked else { return scope }
        scope.lockReason = String(
            format: String(localized: "Stop the query in this tab to switch %@"),
            scope.entityName
        )
        return scope
    }

    // The Safe Mode pull-down names the environment, so where a connection points stays beside what may run there.
    internal var safeModeTitle: String {
        guard let safeMode else { return "" }
        return ConnectionEnvironmentBadge(environment: environment, safeMode: safeMode.level)?.title ?? ""
    }

    internal var safeModeAccessibilityLabel: String? {
        guard let safeMode else { return nil }
        if let badge = ConnectionEnvironmentBadge(environment: environment, safeMode: safeMode.level) {
            return badge.accessibilityLabel
        }
        return String(format: String(localized: "Safe Mode: %@"), safeMode.level.displayName)
    }

    internal func runningText(at now: ContinuousClock.Instant = .now) -> String {
        guard let since = runStartedAt else { return String(localized: "Running") }
        return String(format: String(localized: "Running, %@ s"), Self.elapsedText(since: since, now: now))
    }

    // VoiceOver reads the whole area as one sentence: "Database main, Schema public, connected, Safe Mode: Off".
    internal func accessibilityLabel(at now: ContinuousClock.Instant = .now) -> String {
        var parts: [String] = []
        for scope in [database, schema].compactMap({ $0 }) {
            parts.append(String(
                format: String(localized: "%1$@ %2$@", comment: "A container kind and its name, as in Database main"),
                scope.entityName,
                scope.name
            ))
        }
        switch status {
        case .running:
            parts.append(runningText(at: now))
        case .switchingDatabase:
            parts.append(statusTitle)
        case .connection(let connection):
            parts.append(ConnectionStatusPresentation(connection).accessibilityStatus)
        }
        if let safeModeLabel = safeModeAccessibilityLabel {
            parts.append(safeModeLabel)
        }
        return parts.filter { !$0.isEmpty }.joined(separator: ", ")
    }

    internal static func elapsedText(since start: ContinuousClock.Instant, now: ContinuousClock.Instant) -> String {
        let elapsed = max(.zero, now - start)
        let seconds = Double(elapsed.components.seconds) + Double(elapsed.components.attoseconds) / 1e18
        return seconds.formatted(.number.precision(.fractionLength(1)))
    }
}

// When the area's run spinner shows: never for a run that ends inside the grace, and once shown for at least the dwell,
// so a 9 ms query never flashes it.
internal struct ToolbarRunReveal: Equatable {
    private var activeSince: ContinuousClock.Instant?
    private(set) var revealedAt: ContinuousClock.Instant?

    internal var isRevealed: Bool {
        revealedAt != nil
    }

    // Returns how long until the answer can change, nil when nothing is pending.
    internal mutating func update(
        isRunning: Bool,
        since: ContinuousClock.Instant?,
        now: ContinuousClock.Instant
    ) -> Duration? {
        guard isRunning else {
            activeSince = nil
            guard let revealedAt else { return nil }
            let dwell = LoadingRevealPolicy.remainingDwell(revealedAt: revealedAt, now: now)
            guard dwell > .zero else {
                self.revealedAt = nil
                return nil
            }
            return dwell
        }
        guard revealedAt == nil else { return nil }
        // A known start wins, so a switch to another running tab counts that run's grace, not the previous one's.
        activeSince = since.map { min($0, now) } ?? activeSince ?? now
        let grace = LoadingRevealPolicy.remainingGrace(activeSince: activeSince, now: now)
        guard grace > .zero else {
            revealedAt = now
            return nil
        }
        return grace
    }
}
