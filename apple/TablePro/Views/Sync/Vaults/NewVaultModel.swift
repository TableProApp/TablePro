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
            do {
                vault = try await vaults.service.makeVault(team: teamID, name: trimmedName, owner: knownOwner)
                madeVault = (vault, trimmedName)
            } catch {
                failure = VaultText.failure(error, naming: true)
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
