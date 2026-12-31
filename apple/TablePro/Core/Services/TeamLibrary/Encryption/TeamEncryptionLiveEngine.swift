//
//  TeamEncryptionLiveEngine.swift
//  TablePro
//

import Foundation
import TableProFFI

// The one place the core's calls become the app's types.
extension SyncService: TeamEncryptionEngine {
    nonisolated func encryptionStatus(of team: TeamLibraryTeamInfo) -> TeamEncryptionStatus {
        TeamEncryptionStatus(
            state: team.encryption.map(TeamEncryptionState.init),
            access: team.access.map(TeamLibraryAccess.init),
            unreadableItems: Int(team.unreadableItems),
            waitingItems: Int(team.waitingItems)
        )
    }

    nonisolated func keyStop(team: String) async throws -> TeamKeyStop {
        switch try await teamKeys(team: team).stoppedCause {
        case .restoreWait: .restored
        case .catchUp: .needsConfirmation
        case .restartHeld, nil: .unknown
        }
    }

    nonisolated func checkEncryption(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionCheck {
        TeamEncryptionCheck(try await teamEncryptionReadiness(expectedOwner: owner, teamId: team))
    }

    nonisolated func turnOnEncryption(
        owner: TeamLibraryOwnerArg,
        team: String,
        acknowledging accounts: [String]
    ) async throws -> TeamEncryptionProgress {
        TeamEncryptionProgress(try await turnOnTeamEncryption(expectedOwner: owner, teamId: team, acknowledged: accounts))
    }

    nonisolated func resumeEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress {
        TeamEncryptionProgress(try await resumeTeamConversion(expectedOwner: owner, teamId: team))
    }

    nonisolated func pauseEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws {
        try await pauseTeamConversion(expectedOwner: owner, teamId: team)
    }

    nonisolated func encryptionProgress(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress? {
        try await teamConversion(expectedOwner: owner, teamId: team).map(TeamEncryptionProgress.init)
    }

    nonisolated func answer(
        owner: TeamLibraryOwnerArg,
        team: String,
        _ answers: [TeamItemAnswer]
    ) async throws -> TeamEncryptionProgress {
        let decisions = answers.map {
            TeamItemDecisionArg(kindName: $0.record.kindName, id: $0.record.id, digest: $0.digest, keep: $0.keeps)
        }
        return TeamEncryptionProgress(try await decideTeamItems(expectedOwner: owner, teamId: team, decisions: decisions))
    }

    nonisolated func itemsToSendAgain(owner: TeamLibraryOwnerArg, team: String) async throws -> [TeamEncryptionItem] {
        try await teamItemsToSendAgain(expectedOwner: owner, teamId: team).map(TeamEncryptionItem.init)
    }

    nonisolated func sendAgain(
        owner: TeamLibraryOwnerArg,
        team: String,
        items: [TeamEncryptionItem]
    ) async throws -> TeamPublishInfo {
        try await sendTeamItemsAgain(
            expectedOwner: owner,
            teamId: team,
            items: items.map { TeamLibraryItemRef(kind: $0.kind, id: $0.id) }
        )
    }

    nonisolated func restartLoss(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamRestartLoss {
        let preview = try await teamRestartPreview(expectedOwner: owner, teamId: team)
        return TeamRestartLoss(
            localItems: Int(preview.localItems),
            newerOnServer: Int(preview.newerOnServer),
            onlyOnServer: Int(preview.onlyOnServer)
        )
    }

    nonisolated func removeUnreadableItems(owner: TeamLibraryOwnerArg, team: String) async throws -> Int {
        Int(try await removeUnreadableTeamItems(expectedOwner: owner, teamId: team))
    }
}

private extension Date {
    init(milliseconds: Int64) {
        self.init(timeIntervalSince1970: TimeInterval(milliseconds) / 1_000)
    }
}

private extension TeamEncryptionState {
    init(_ tag: TeamEncryptionTag) {
        self = switch tag {
        case .unavailable: .unavailable
        case .off(let requiredAfterMs): .off(requiredAfter: requiredAfterMs.map(Date.init(milliseconds:)))
        case .sealing: .sealing
        case .sealed: .sealed
        case .undone: .undone
        case .serverTooOld: .serverTooOld
        }
    }
}

private extension TeamLibraryAccess {
    init(_ tag: TeamAccessTag) {
        self = switch tag {
        case .ready: .ready
        case .waitingForConfirmation: .waitingForConfirmation
        case .noTeamKey: .noTeamKey
        case .noAccountKeys: .noAccountKeys
        case .signInNeeded: .signInNeeded
        case .approvalNeeded: .approvalNeeded
        case .rotationDue: .rotationDue
        case .restartHeld: .restartHeld
        case .keyStopped: .keyStopped(.unknown)
        case .compareWords: .compareWords
        case .keyEnded: .keyEnded
        case .updateNeeded: .updateNeeded
        case .rotationBlocked: .rotationBlocked
        }
    }
}

private extension TeamEncryptionItem {
    init(_ info: TeamNamedItemInfo) {
        self.init(kind: info.item.kind, id: info.item.id, name: info.name)
    }
}

private extension TeamEncryptionCheck {
    init(_ info: TeamEncryptionReadinessInfo) {
        self.init(
            state: TeamEncryptionState(info.state),
            itemCount: Int(info.unsealed),
            blockers: info.blockers.map(Blocker.init),
            people: info.people.map(Person.init),
            isSoleHolder: info.soleHolder
        )
    }
}

private extension TeamEncryptionCheck.Blocker {
    init(_ tag: TeamEncryptionBlockerTag) {
        self = switch tag {
        case .notHolder: .notHolder
        case .rotationDue: .rotationDue
        case .stoppedDevice: .stoppedDevice
        case .unsentEdits(let count): .unsentEdits(Int(count))
        case .openConflicts(let count): .openConflicts(Int(count))
        case .tooLarge(let items): .tooLarge(items.map(TeamEncryptionItem.init))
        case .unknown(let code): .unknown(code: code)
        }
    }
}

private extension TeamEncryptionCheck.Reason {
    init(_ tag: TeamRiskReasonTag) {
        self = switch tag {
        case .noKeys: .noKeys
        case .notConfirmed: .notConfirmed
        case .licenseKey: .licenseKey
        case .oldApp: .oldApp
        case .unknown(let code): .unknown(code: code)
        }
    }
}

private extension TeamEncryptionCheck.Person {
    init(_ info: TeamPersonAtRiskInfo) {
        self.init(
            account: info.account,
            name: info.name,
            email: info.email,
            isYou: info.isSelf,
            reasons: info.reasons.map(TeamEncryptionCheck.Reason.init),
            devices: info.devices.map {
                TeamEncryptionCheck.Device(
                    id: $0.device,
                    name: $0.name,
                    platform: $0.platform,
                    appVersion: $0.appVersion,
                    lastSeen: $0.lastSeenMs.map(Date.init(milliseconds:))
                )
            }
        )
    }
}

private extension TeamEncryptionProgress {
    init(_ info: TeamConversionInfo) {
        self.init(
            phase: Phase(info.phase),
            done: Int(info.done),
            total: Int(info.total),
            undecided: info.undecided.map(TeamItemToDecide.init)
        )
    }
}

private extension TeamEncryptionProgress.Phase {
    init(_ tag: TeamConversionPhaseTag) {
        self = switch tag {
        case .converting: .converting
        case .paused: .paused
        case .waitingForDecisions: .waitingForDecisions
        case .waitingForNetwork: .waitingForNetwork
        case .failed(let code): .failed(code: code)
        case .done: .done
        }
    }
}

private extension TeamItemToDecide {
    init(_ info: TeamUndecidedItemInfo) {
        self.init(
            record: Record(kindName: info.kindName, id: info.id),
            kind: info.kind,
            digest: info.digest,
            name: info.name,
            connection: info.connection.map(Connection.init),
            query: info.query,
            others: info.others.map { Member(path: $0.path, value: $0.value) },
            reason: Reason(info.reason),
            destinationChanged: info.destinationChanged
        )
    }
}

private extension TeamItemToDecide.Connection {
    init(_ info: TeamConnectionShownInfo) {
        self.init(
            engine: info.engine,
            host: info.host,
            port: info.port,
            database: info.database,
            username: info.username,
            sshHost: info.sshHost,
            tunnelCommand: info.tunnelCommand,
            startupCommands: info.startupCommands
        )
    }
}

private extension TeamItemToDecide.Reason {
    init(_ tag: TeamUndecidedReasonTag) {
        self = switch tag {
        case .sameId: .sameId
        case .notApplied: .notApplied
        case .waitingForApproval: .waitingForApproval
        case .newDestination: .newDestination
        case .changed: .changed
        case .notOnThisDevice: .notOnThisDevice
        case .noLocalCopy: .noLocalCopy
        case .unreadable: .unreadable
        case .refused(let code): .refused(code: code)
        }
    }
}
