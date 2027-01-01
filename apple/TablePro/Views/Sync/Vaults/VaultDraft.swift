//
//  VaultDraft.swift
//  TablePro
//

import Combine
import Foundation
import TableProFFI

// The people a sheet is about to put in a vault, each with what they may do in it.
@MainActor
internal final class VaultDraft: ObservableObject {
    struct Entry: Identifiable, Equatable {
        let person: VaultPersonInfo
        var role: TeamRoleTag
        var refusal: String?

        var id: String { person.account }
    }

    // The server counts Unicode scalars, after it drops control and format characters.
    nonisolated static let nameLimit = 100
    nonisolated static let roles: [TeamRoleTag] = [.admin, .editor, .member]

    @Published var entries: [Entry] = []

    // A team's first vault takes someone with their role in the team and no other.
    let usesTeamRoles: Bool

    init(usesTeamRoles: Bool = false) {
        self.usesTeamRoles = usesTeamRoles
    }

    // Whoever may still be picked. Someone without a seat can't be added (core ADR 0160).
    func choices(from candidates: [TeamPerson]) -> [TeamPerson] {
        let picked = Set(entries.map(\.id))
        return candidates.filter { candidate in
            candidate.hasSeat && candidate.role != .owner && !candidate.person.isSelf && !picked.contains(candidate.person.account)
                && (!usesTeamRoles || candidate.role != nil)
        }
    }

    func add(_ people: [TeamPerson]) {
        let picked = Set(entries.map(\.id))
        entries += people.filter { !picked.contains($0.person.account) }.map { person in
            Entry(person: person.person, role: usesTeamRoles ? person.role ?? .member : .member)
        }
    }

    // A role that changed on the web since the person was picked, which the first vault refused.
    func readTeamRoles(from candidates: [TeamPerson]) {
        guard usesTeamRoles else { return }
        for index in entries.indices {
            guard let role = candidates.first(where: { $0.person.account == entries[index].id })?.role else { continue }
            entries[index].role = role
        }
    }

    func remove(_ account: String) {
        entries.removeAll { $0.id == account }
    }

    // One at a time: the server takes one person a call. Whoever went in leaves the list, so a retry sends only the rest.
    // The first refusal, or nil when everyone is in.
    func putPeople(in vault: String, through service: any TeamVaultsService) async -> String? {
        var first: String?
        for entry in entries {
            do {
                _ = try await service.putVaultPerson(vault: vault, person: entry.person, role: entry.role)
                remove(entry.id)
            } catch {
                let refusal = VaultText.failure(error, person: VaultText.name(entry.person))
                    ?? String(localized: "Something went wrong. Try again.")
                first = first ?? refusal
                if let index = entries.firstIndex(where: { $0.id == entry.id }) {
                    entries[index].refusal = refusal
                }
            }
        }
        return first
    }
}
