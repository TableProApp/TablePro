//
//  NewVaultModel.swift
//  TablePro
//

import Combine
import Foundation
import TableProFFI

// New Vault…: the vault first, then its people. Once it is made only the people left over are sent again.
@MainActor
internal final class NewVaultModel: ObservableObject {
    @Published var name = ""
    @Published var teamID: String {
        didSet {
            if teamID != oldValue { draft.entries = [] }
        }
    }
    @Published private(set) var isWorking = false
    @Published private(set) var failure: String?
    @Published private(set) var madeVault: (id: String, name: String)?
    // The answer to Create was lost. Only the same name in the same team leads to the vault it may have made.
    @Published private var asked: (team: String, name: String)?

    // The server answers these only where no earlier call with the same name made a vault either.
    private static let noneMade: Set<String> = ["sync.not_found", "sync.validation_failed", "sync.too_many_vaults"]
    // This call made none, and an earlier one may have. Any other failure can hide a vault.
    private static let refusals: Set<String> = [
        "sync.seat_required", "sync.feature_required", "sync.license_expired", "sync.device_removed", "sync.device_not_approved",
        "sync.interactive_sign_in_required", "sync.step_up_required", "sync.rate_limited", "sync.server_too_old", "sync.signed_out"
    ]

    let teams: [VaultTeam]
    let draft = VaultDraft()
    private let vaults: TeamVaults
    private var peopleObserver: AnyCancellable?

    init(teams: [VaultTeam], teamID: String, vaults: TeamVaults = .shared) {
        self.teams = teams
        self.teamID = teamID
        self.vaults = vaults
        peopleObserver = vaults.$lists.map { _ in }
            .merge(with: vaults.$answered.map { _ in })
            .dropFirst(2)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in self?.objectWillChange.send() }
    }

    func readPeople() async {
        failure = nil
        do {
            try await vaults.load(teamID)
        } catch {
            failure = VaultText.failure(error)
        }
    }

    var team: VaultTeam? { teams.first { $0.id == teamID } }

    var mayExist: Bool { asked != nil }

    var canChange: Bool { madeVault == nil && !mayExist }

    var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    var knowsPeople: Bool { vaults.knowsPeople(of: teamID) }

    var candidates: [TeamPerson] { vaults.people(of: teamID) }

    var owner: VaultPersonInfo? { candidates.first { $0.role == .owner }?.person }

    // Nil while the list names nobody as the Owner, who has to open the vault too.
    var knownOwner: VaultPersonInfo? {
        owner.flatMap { $0.isSelf || $0.name != nil || $0.email != nil ? $0 : nil }
    }

    // Not while the list is still on its way.
    var missesOwner: Bool { knownOwner == nil && vaults.answered.contains(teamID) }

    var isNameTooLong: Bool { trimmedName.unicodeScalars.count > VaultDraft.nameLimit }

    var canCreate: Bool {
        !isWorking && (madeVault != nil || !trimmedName.isEmpty && !isNameTooLong && knownOwner != nil)
    }

    // True once the vault is there with everyone in it.
    func create() async -> Bool {
        guard canCreate else { return false }
        isWorking = true
        failure = nil
        defer { isWorking = false }
        let vault: String
        if let madeVault {
            vault = madeVault.id
        } else {
            let (team, name) = asked ?? (teamID, trimmedName)
            do {
                vault = try await vaults.service.makeVault(team: team, name: name, owner: knownOwner)
                madeVault = (vault, name)
                asked = nil
            } catch {
                if case .Failed(let info)? = error as? CoreError {
                    let hidesVault = !Self.noneMade.contains(info.code) && (mayExist || !Self.refusals.contains(info.code))
                    asked = hidesVault ? (team, name) : nil
                }
                failure = VaultText.makeFailure(error, mayExist: mayExist)
                return false
            }
        }
        let refusal = await draft.putPeople(in: vault, through: vaults.service)
        _ = try? await vaults.load(teamID)
        guard refusal == nil else {
            failure = String(localized: "The vault is made, but not everyone is in it yet.")
            return false
        }
        return true
    }
}
