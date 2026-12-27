//
//  TeamEncryptionEngine.swift
//  TablePro
//

import Foundation
import TableProFFI

// Team encryption on the core engine, in the app's own types (core ADR 0152). A call for another sign-in's owner is
// refused with `sync.team_library.other_owner`, as Team Library's are.
nonisolated protocol TeamEncryptionEngine: Sendable {
    // Read with the team itself, so the list and the notices need no extra call.
    func encryptionStatus(of team: TeamLibraryTeamInfo) -> TeamEncryptionStatus
    // Why the team's key stopped on this Mac, which `encryptionStatus` can't tell.
    func keyStop(team: String) async throws -> TeamKeyStop
    func checkEncryption(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionCheck
    // On an encrypted team it checks again for items left in the clear.
    // Answers `sync.step_up_required` before a fresh step-up, and `sync.team_library.not_ready` once the check is out
    // of date.
    func turnOnEncryption(owner: TeamLibraryOwnerArg, team: String, acknowledging accounts: [String]) async throws -> TeamEncryptionProgress
    func resumeEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress
    func pauseEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws
    // Never waits on the network. Nil before the first sync of a run, and once encrypted after a relaunch.
    func encryptionProgress(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress?
    func answer(owner: TeamLibraryOwnerArg, team: String, _ answers: [TeamItemAnswer]) async throws -> TeamEncryptionProgress
    // Reads the server.
    func itemsToSendAgain(owner: TeamLibraryOwnerArg, team: String) async throws -> [TeamEncryptionItem]
    func sendAgain(owner: TeamLibraryOwnerArg, team: String, items: [TeamEncryptionItem]) async throws -> TeamPublishInfo
    func restartLoss(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamRestartLoss
    // How many went.
    func removeUnreadableItems(owner: TeamLibraryOwnerArg, team: String) async throws -> Int
    func createTeamKeys(team: String) async throws
}
