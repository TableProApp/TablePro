//
//  SafeModeFloor.swift
//  TablePro
//

import Foundation
import TableProUIModels

internal struct SafeModeFloor: Equatable, Sendable {
    internal enum Reason: Equatable, Sendable {
        case readOnlyEngine
        case remoteDatabaseFile
        case managedPolicy
        case agentMode
    }

    let level: SafeModeLevel
    let reason: Reason

    static func resolve(
        isEngineReadOnly: Bool,
        opensRemoteDatabaseFile: Bool,
        managedMinimum: SafeModeLevel?,
        isAgentModeActive: Bool = false
    ) -> SafeModeFloor? {
        var candidates: [SafeModeFloor] = []
        if isEngineReadOnly {
            candidates.append(SafeModeFloor(level: .readOnly, reason: .readOnlyEngine))
        }
        if opensRemoteDatabaseFile {
            candidates.append(SafeModeFloor(level: .readOnly, reason: .remoteDatabaseFile))
        }
        if let managedMinimum, managedMinimum != .silent {
            candidates.append(SafeModeFloor(level: managedMinimum, reason: .managedPolicy))
        }
        if isAgentModeActive {
            candidates.append(SafeModeFloor(level: .alert, reason: .agentMode))
        }
        return candidates.max { $0.level.strictness < $1.level.strictness }
    }

    func allows(_ candidate: SafeModeLevel) -> Bool {
        candidate.strictness >= level.strictness
    }

    func raising(_ candidate: SafeModeLevel) -> SafeModeLevel {
        allows(candidate) ? candidate : level
    }

    var summary: String {
        switch reason {
        case .readOnlyEngine: return String(localized: "Read-only database")
        case .remoteDatabaseFile: return String(localized: "Read-only file copy")
        case .managedPolicy: return String(localized: "Required by your organization")
        case .agentMode: return String(localized: "Writes wait for you")
        }
    }

    var explanation: String {
        switch reason {
        case .readOnlyEngine:
            return String(localized: "This database only runs read queries, so the connection is always Read-Only.")
        case .remoteDatabaseFile:
            return String(
                localized: "The database is a copy of a file on the SSH server, and changes are never written back, so the connection is always Read-Only."
            )
        case .managedPolicy:
            return String(
                format: String(localized: "Your organization requires Safe Mode to be at least %@ on every connection."),
                level.presentation.name(proof: .current)
            )
        case .agentMode:
            return String(
                localized: "An Assistant conversation on this connection can run queries, so every write waits for you."
            )
        }
    }
}

internal extension SafeModeFloor {
    static func levels(allowedBy floor: SafeModeFloor?) -> [SafeModeLevel] {
        SafeModeLevel.allCases.filter { floor?.allows($0) ?? true }
    }

    // The level a refusal at Read-Only tells the user to switch to: the weakest the menu offers above `floor`, never
    // below Alert. Nil when the floor itself is Read-Only.
    static func levelThatWrites(above floor: SafeModeLevel?) -> SafeModeLevel? {
        guard let floor, floor.strictness > SafeModeLevel.alert.strictness else { return .alert }
        return floor.blocksAllWrites ? nil : floor
    }
}
