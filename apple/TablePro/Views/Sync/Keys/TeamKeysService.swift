//
//  TeamKeysService.swift
//  TablePro
//

import Foundation
import TableProFFI

// A team as the account's profile names it: its scope name (`team_...`), its name and this person's role in it.
nonisolated internal struct TeamKeysTeam: Hashable, Sendable {
    let id: String
    let name: String
    let role: TeamRoleTag?
    // For a vault, the team it is of: its page is where each person finds their own words.
    let vaultOf: String?

    init(id: String, name: String, role: TeamRoleTag?, vaultOf: String? = nil) {
        self.id = id
        self.name = name
        self.role = role
        self.vaultOf = vaultOf
    }

    var pageName: String { vaultOf ?? name }

    init(_ membership: AccountMembership) {
        self.init(id: membership.teamID, name: membership.teamName, role: Self.role(membership.role))
    }

    // Owners and admins confirm members and rotate at any time (core ADR 0056, Teams).
    var managesKeys: Bool {
        role == .owner || role == .admin
    }

    static func role(_ code: String) -> TeamRoleTag? {
        switch code {
        case "owner": .owner
        case "admin": .admin
        case "editor": .editor
        case "member": .member
        default: nil
        }
    }
}

// What someone who was taken out is no longer in.
nonisolated internal enum TeamAbsence: Equatable, Sendable {
    case vault
    case team
}

nonisolated internal struct TeamMemberKeys: Equatable, Sendable, Identifiable {
    let account: String
    let name: String?
    let email: String?
    let isYou: Bool
    let role: TeamRoleTag
    let status: MemberKeyStatusTag
    // Whether they hold the current key, which neither `updateNeeded` nor `awaitingConfirmation` says.
    let isHolder: Bool
    // A key can still wait for the words of someone who was taken out. Comparing them settles that, and no key goes to them.
    var absence: TeamAbsence?

    var id: String { account }

    var shownAs: ShownAsInfo { ShownAsInfo(name: name, email: email) }

    var displayName: String {
        name ?? email ?? (isYou ? String(localized: "Unknown person") : Self.unnamed(account))
    }

    // An older server tells names only to the team's owner and admins. The end of the account's id keeps two people apart.
    static func unnamed(_ account: String) -> String {
        String(format: String(localized: "Unknown person (%@)"), String(account.suffix(6)).uppercased())
    }
}

nonisolated internal struct TeamStoppedDevice: Equatable, Sendable, Identifiable {
    let account: String
    let device: String
    let ownerName: String?
    let deviceName: String?
    let version: UInt32
    let canReconfirm: Bool
    // Your account confirmed it again already, so once more changes nothing.
    let isConfirmedAgain: Bool

    var id: String { device }
}

// A secret a removed party could read: the connection that holds it, by name and driver while this Mac still has it,
// and the envelope table's secret kind, such as `password` or `plugin.<field id>` (core ADR 0056, Old data).
nonisolated internal struct TeamCredentialToRotate: Equatable, Sendable, Identifiable {
    let envelope: String
    let connectionName: String?
    let driver: String?
    let fieldKey: String

    var id: String { envelope }
}

// Whose words come before this Mac uses a newer key it already has. They may have left since, and then no list has them.
nonisolated internal struct TeamNewestKeyWait: Equatable, Sendable {
    let person: VaultPersonInfo
    // Their words or keys didn't match before, so no other keys are on offer to accept.
    let wordsDiffer: Bool
}

nonisolated internal struct TeamKeysSnapshot: Equatable, Sendable {
    let version: UInt32?
    let state: KeyVersionStateTag
    let stoppedCause: StopCauseTag?
    let rotationDue: Bool
    let holder: Bool
    let members: [TeamMemberKeys]
    let stoppedDevices: [TeamStoppedDevice]
    // This account is the team's only owner or admin while another member holds the key (core ADR 0106).
    var soleConfirmer = false
    // False while this Mac has the version but not yet the key objects that say who holds it (core ADR 0118).
    var holdersKnown = true
    // False until a pass read the team's roster, as right after the web portal made the team (core ADR 0120).
    var rosterKnown = true
    // A newer key of the team, or of this account, is one only a newer TablePro reads (core ADR 0051, Key suites).
    var needsUpdate = false
    // While set, the core changes no key and confirms nobody.
    var newestKeyWait: TeamNewestKeyWait?

    func member(_ account: String) -> TeamMemberKeys? {
        members.first { $0.account == account }
    }
}

// The team key flows of the core's sync service (core ADR 0056, Pins and Teams), so the screens run over a fake.
nonisolated internal protocol TeamKeysService: AnyObject, Sendable {
    func teamKeys(team: String) async throws -> TeamKeysSnapshot
    func ownFingerprint() async throws -> FingerprintInfo
    func accountFingerprint(account: String, shownAs: ShownAsInfo?) async throws -> FingerprintInfo
    func compareFingerprintQr(account: String, text: String, shownAs: ShownAsInfo) async throws -> ScannedCodeInfo
    func wordsCompared(account: String, ik: String, shownAs: ShownAsInfo) async throws
    func accountWordsDiffer(account: String, ik: String) async throws
    func accountKeyChange(account: String, shownAs: ShownAsInfo?) async throws -> KeyChangeInfo?
    func acceptKeyChange(account: String, offeredIk: String, compared: Bool, shownAs: ShownAsInfo) async throws
    func createTeamKeys(team: String) async throws
    func confirmMember(team: String, account: String, shownAs: ShownAsInfo) async throws
    func rotateTeamKey(team: String, remove: [String]) async throws
    func restartTeamKey(team: String, confirm: [String]) async throws
    func heldTeamRestart(team: String) async throws -> HeldRestartInfo?
    func acceptTeamRestart(team: String, signerIk: String) async throws
    func credentialsToRotate(team: String) async throws -> [TeamCredentialToRotate]
    func keyNotices() async throws -> [KeyNoticeInfo]
    func dismissKeyNotice(notice: String) async throws
    func syncKeysNow() async throws
}
