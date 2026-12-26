//
//  TeamEncryptionLiveEngine.swift
//  TablePro
//

import Foundation
import TableProFFI

// The one place the core's calls become the app's types. The core has none of them yet, so no team has a state, no
// screen offers a call and each call answers as the core does for one it doesn't have.
extension SyncService: TeamEncryptionEngine {
    nonisolated func encryptionStatus(of team: TeamLibraryTeamInfo) -> TeamEncryptionStatus {
        .unknown
    }

    nonisolated func checkEncryption(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionCheck {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func turnOnEncryption(
        owner: TeamLibraryOwnerArg,
        team: String,
        acknowledging accounts: [String]
    ) async throws -> TeamEncryptionProgress {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func resumeEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func pauseEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func encryptionProgress(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress? {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func answer(
        owner: TeamLibraryOwnerArg,
        team: String,
        _ answers: [TeamItemAnswer]
    ) async throws -> TeamEncryptionProgress {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func itemsToSendAgain(owner: TeamLibraryOwnerArg, team: String) async throws -> [TeamEncryptionItem] {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func sendAgain(
        owner: TeamLibraryOwnerArg,
        team: String,
        items: [TeamEncryptionItem]
    ) async throws -> TeamPublishInfo {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func restartLoss(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamRestartLoss {
        throw TeamLibraryFailure.unavailable
    }

    nonisolated func removeUnreadableItems(owner: TeamLibraryOwnerArg, team: String) async throws {
        throw TeamLibraryFailure.unavailable
    }
}
