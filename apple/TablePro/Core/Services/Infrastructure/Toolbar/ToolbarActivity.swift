//
//  ToolbarActivity.swift
//  TablePro
//

import Foundation

// What the toolbar's centre says about the connection on screen. The rail and the window subtitle name the connection
// itself, so this starts at the database.
internal struct ToolbarActivity: Equatable {
    internal enum Status: Equatable {
        case connected
        case running(since: ContinuousClock.Instant?)
        case connecting
        case reconnecting
        case disconnected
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
    internal let failureMessage: String?

    internal static let empty = ToolbarActivity(
        database: nil,
        schema: nil,
        status: .disconnected,
        safeMode: nil,
        failureMessage: nil
    )

    internal var isRunning: Bool {
        if case .running = status { return true }
        return false
    }

    internal var isBusy: Bool {
        switch status {
        case .running, .connecting, .reconnecting: true
        case .connected, .disconnected: false
        }
    }

    // A session dialing for the first time is in the window's `.connecting` phase; one the health monitor redials
    // keeps its `.connected` phase while the session reports `.connecting`.
    internal static func resolve(
        phase: ConnectionWindowPhase?,
        connectionState: ToolbarConnectionState?,
        isExecuting: Bool,
        executionStartedAt: ContinuousClock.Instant?,
        switchable: [ContainerSwitchTarget],
        isFileBased: Bool,
        database: Scope?,
        schema: Scope?,
        safeMode: SafeModeStatus?,
        runLocked: [ContainerSwitchTarget] = []
    ) -> ToolbarActivity {
        let status: Status
        var failureMessage: String?
        switch (phase, connectionState) {
        case (.connecting, _):
            status = .connecting
        case (_, .connected?):
            status = isExecuting ? .running(since: executionStartedAt) : .connected
        case (_, .connecting?):
            status = .reconnecting
        case (_, .error(let message)?):
            status = .disconnected
            failureMessage = message.isEmpty ? nil : message
        default:
            status = .disconnected
        }
        let showsDatabase = !isFileBased && switchable.contains(.database)
        let showsSchema = switchable.contains(.schema) && !(schema?.name.isEmpty ?? true)
        return ToolbarActivity(
            database: showsDatabase ? locking(database, when: runLocked.contains(.database)) : nil,
            schema: showsSchema ? locking(schema, when: runLocked.contains(.schema)) : nil,
            status: status,
            safeMode: safeMode,
            failureMessage: failureMessage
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

    internal func statusText(at now: ContinuousClock.Instant = .now) -> String {
        switch status {
        case .connected:
            return String(localized: "Connected")
        case .running(let since):
            guard let since else { return String(localized: "Running") }
            return String(format: String(localized: "Running, %@ s"), Self.elapsedText(since: since, now: now))
        case .connecting:
            return String(localized: "Connecting")
        case .reconnecting:
            return String(localized: "Reconnecting")
        case .disconnected:
            return String(localized: "Disconnected")
        }
    }

    // VoiceOver reads the whole area as one sentence: "Database main, Schema public, Connected, Safe Mode: Silent".
    internal func accessibilityLabel(at now: ContinuousClock.Instant = .now) -> String {
        var parts: [String] = []
        for scope in [database, schema].compactMap({ $0 }) {
            parts.append(String(
                format: String(localized: "%1$@ %2$@", comment: "A container kind and its name, as in Database main"),
                scope.entityName,
                scope.name
            ))
        }
        parts.append(statusText(at: now))
        if let safeMode {
            parts.append(String(format: String(localized: "Safe Mode: %@"), safeMode.level.displayName))
        }
        return parts.joined(separator: ", ")
    }

    internal static func elapsedText(since start: ContinuousClock.Instant, now: ContinuousClock.Instant) -> String {
        let elapsed = max(.zero, now - start)
        let seconds = Double(elapsed.components.seconds) + Double(elapsed.components.attoseconds) / 1e18
        return seconds.formatted(.number.precision(.fractionLength(1)))
    }
}
