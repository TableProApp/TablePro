//
//  TeamVaults.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI

internal struct VaultTeam: Hashable, Identifiable, Sendable {
    let id: String
    let name: String
}

// Someone of the team. The role is the one in the team, nil where only a vault other than the first names them.
internal struct TeamPerson: Equatable {
    let person: VaultPersonInfo
    let role: TeamRoleTag?
    let hasSeat: Bool
}

// What the server says of each team's vaults: every vault to the team's owner and admins, their own to anyone else.
// The menus read it, and the Settings pages load it anew. A team the server keeps closed has no entry, and shows
// nothing of vaults.
@MainActor
internal final class TeamVaults: ObservableObject {
    static let shared = TeamVaults(
        service: TeamVaultsLiveService.shared,
        signedInWithLicenseKey: { FeatureAccess.shared.state.signInMethod == .licenseKey },
        hasLibrary: { FeatureAccess.shared.isAvailable(.teamLibrary) }
    )

    private static let logger = Logger(subsystem: "com.TablePro", category: "TeamVaults")
    // A pass ends every few minutes, and only a menu waits for this list.
    private static let readInterval: TimeInterval = 600

    @Published private(set) var lists: [String: TeamVaultsInfo] = [:]
    @Published private(set) var teams: [VaultTeam] = []
    // Teams the library still reads though their plan or the server's license ended. The server's list says nothing of it.
    @Published private(set) var pausedTeams: Set<String> = []
    // Why the latest read of a team's list failed.
    @Published private(set) var failures: [String: String] = [:]
    // Teams whose list was asked for and answered, a failure included.
    @Published private(set) var answered: Set<String> = []
    let service: any TeamVaultsService
    // Such a sign-in changes no vault, and the server gives it no names.
    private let signedInWithLicenseKey: @MainActor () -> Bool
    // False once no plan gives this account the library: it only reads then.
    private let hasLibrary: @MainActor () -> Bool
    private let now: @MainActor () -> Date
    private var reads: [String: Int] = [:]
    private var readAt: [String: Date] = [:]
    private var signIn = 0
    private var scopes: [String: String] = [:]
    // The library syncs a vault other than the first of these.
    private var teamsWithVaults: Set<String> = []
    private var observers: Set<AnyCancellable> = []

    init(
        service: any TeamVaultsService,
        signedInWithLicenseKey: @escaping @MainActor () -> Bool = { false },
        hasLibrary: @escaping @MainActor () -> Bool = { true },
        now: @escaping @MainActor () -> Date = Date.init
    ) {
        self.service = service
        self.signedInWithLicenseKey = signedInWithLicenseKey
        self.hasLibrary = hasLibrary
        self.now = now
    }

    func start(following library: TeamLibrary = .shared) {
        guard observers.isEmpty else { return }
        library.$vaultScopes
            .sink { [weak self] scopes in self?.follow(scopes) }
            .store(in: &observers)
        library.engineChanges
            .sink { [weak self] in
                Task { @MainActor [weak self] in await self?.readStale() }
            }
            .store(in: &observers)
    }

    // A team whose vaults have a place to show: the person has one to pick, or may make the second.
    func offersVaults(_ teamID: String) -> Bool {
        guard let list = lists[teamID], !signedInWithLicenseKey() else { return false }
        return canMake(in: teamID) || list.vaults.count > 1
    }

    func canMake(in teamID: String) -> Bool {
        lists[teamID]?.canMake == true && hasSeat(in: teamID) && !isPaused(teamID) && !signedInWithLicenseKey()
    }

    // The server makes vaults for people with a seat, and its list doesn't say so.
    private func hasSeat(in teamID: String) -> Bool {
        people(of: teamID).first(where: \.person.isSelf)?.hasSeat ?? true
    }

    // The server then still takes people out, lets them leave and deletes, and refuses every other change.
    func isPaused(_ teamID: String) -> Bool {
        pausedTeams.contains(teamID) || !hasLibrary()
    }

    var teamsToMakeIn: [VaultTeam] {
        teams.filter { canMake(in: $0.id) }
    }

    // Only for a team known to have vaults: another one may be on a server that has none.
    func listFailure(of teamID: String) -> String? {
        lists[teamID] == nil && teamsWithVaults.contains(teamID) ? failures[teamID] : nil
    }

    func titles(of teamID: String) -> [String: String] {
        VaultTitles.of(lists[teamID]?.vaults ?? [])
    }

    func vault(_ id: String, of teamID: String) -> VaultInfo? {
        lists[teamID]?.vaults.first { $0.id == id }
    }

    // False while the team's member list isn't read, when `people(of:)` has only those a vault names.
    func knowsPeople(of teamID: String) -> Bool {
        lists[teamID].flatMap(Self.teamPeople) != nil
    }

    // Everyone of the team, in a vault with this account or not.
    func people(of teamID: String) -> [TeamPerson] {
        guard let list = lists[teamID] else { return [] }
        return (Self.teamPeople(list) ?? Self.peopleOfVaults(list)).sorted { left, right in
            let names = (VaultText.name(left.person), VaultText.name(right.person))
            let order = names.0.localizedStandardCompare(names.1)
            return order == .orderedSame ? left.person.account < right.person.account : order == .orderedAscending
        }
    }

    private static func teamPeople(_ list: TeamVaultsInfo) -> [TeamPerson]? {
        list.teamPeople?.map { TeamPerson(person: $0.person, role: $0.role, hasSeat: $0.hasSeat) }
    }

    private static func peopleOfVaults(_ list: TeamVaultsInfo) -> [TeamPerson] {
        var found: [String: TeamPerson] = [:]
        for vault in list.vaults {
            for member in vault.people where found[member.person.account] == nil || vault.isFirst {
                // The first vault's roles are the team's, and so is the Owner's in each.
                let role = vault.isFirst || member.role == .owner ? member.role : nil
                found[member.person.account] = TeamPerson(person: member.person, role: role, hasSeat: member.hasSeat)
            }
        }
        return Array(found.values)
    }

    // A read still out when a newer one starts changes nothing here, and its caller still gets its own answer.
    @discardableResult
    func load(_ teamID: String) async throws -> TeamVaultsInfo? {
        let read = (reads[teamID] ?? 0) + 1
        reads[teamID] = read
        readAt[teamID] = now()
        let started = signIn
        let loaded: TeamVaultsInfo?
        do {
            loaded = try await service.teamVaults(team: teamID)
        } catch {
            if started == signIn { noteAnswer(teamID) }
            guard case .Failed(let info)? = error as? CoreError, info.code == "sync.not_found" else {
                if started == signIn, reads[teamID] == read {
                    failures[teamID] = VaultText.failure(error)
                }
                throw error
            }
            loaded = nil
        }
        guard started == signIn else { return nil }
        if reads[teamID] == read, failures[teamID] != nil {
            failures[teamID] = nil
        }
        if reads[teamID] == read, lists[teamID] != loaded {
            lists[teamID] = loaded
        }
        noteAnswer(teamID)
        return loaded
    }

    private func noteAnswer(_ teamID: String) {
        guard !answered.contains(teamID) else { return }
        answered.insert(teamID)
    }

    func follow(_ scopes: [TeamLibraryScope]) {
        if scopes.isEmpty {
            signIn += 1
            self.scopes = [:]
            teamsWithVaults = []
            lists = [:]
            failures = [:]
            answered = []
            teams = []
            pausedTeams = []
            readAt = [:]
            return
        }
        let next = Dictionary(scopes.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
        let named = Dictionary(scopes.map { ($0.teamID, $0.teamName) }, uniquingKeysWith: { first, _ in first })
            .map { VaultTeam(id: $0.key, name: $0.value) }
            .sorted { ($0.name.localizedLowercase, $0.id) < ($1.name.localizedLowercase, $1.id) }
        if named != teams {
            teams = named
        }
        let paused = Set(scopes.filter(\.isPaused).map(\.teamID))
        if paused != pausedTeams {
            pausedTeams = paused
        }
        teamsWithVaults = Set(scopes.filter { $0.id != $0.teamID }.map(\.teamID))
        guard next != self.scopes else { return }
        self.scopes = next
        for team in named {
            read(team.id)
        }
    }

    private func readStale() async {
        for team in teams where readAt[team.id].map({ now().timeIntervalSince($0) >= Self.readInterval }) ?? true {
            read(team.id)
        }
    }

    private func read(_ teamID: String) {
        Task {
            do {
                try await load(teamID)
            } catch {
                readAt[teamID] = nil
                Self.logger.notice("Could not read a team's vaults: \(error.publicLogShape, privacy: .public)")
            }
        }
    }
}
