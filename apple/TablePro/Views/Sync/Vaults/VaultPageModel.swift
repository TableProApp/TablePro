//
//  VaultPageModel.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI

// One vault's page: who is in it, its key on this Mac, and what this person may change (core ADR 0160, 0163).
@MainActor
internal final class VaultPageModel: ObservableObject {
    enum Work: Equatable {
        case renaming
        case adding
        case changingRole(String)
        case removing(String)
        case leaving
        case deleting
        case startingKey
    }

    struct Removal: Identifiable, Equatable {
        let member: VaultMemberInfo
        let risk: VaultRemovalRisk?
        var id: String { member.person.account }
    }

    struct Leaving: Identifiable, Equatable {
        let unsent: Int?
        let isOnlyHolder: Bool
        var id: String { "\(unsent.map(String.init) ?? "unread")-\(isOnlyHolder)" }
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "VaultPage")

    @Published private(set) var vault: VaultInfo?
    // Its name, with a number when another vault of the team has that name too.
    @Published private(set) var title = ""
    @Published private(set) var keyState: VaultKeyInfo?
    @Published private(set) var hasLoaded = false
    @Published private(set) var loadFailure: String?
    @Published private(set) var work: Work?
    @Published private(set) var keys: TeamKeysModel?
    // Left, deleted or taken out: the page goes.
    @Published private(set) var isGone = false
    // The plan ended: people can still be taken out, leave and delete, and nothing else changes.
    @Published private(set) var isPaused = false
    @Published var name = ""
    @Published var failure: AccountActionFailure?
    @Published var pendingRemoval: Removal?
    @Published var pendingLeave: Leaving?
    @Published var asksDeletion = false
    @Published var addsPeople = false

    let vaultID: String
    let team: VaultTeam
    let vaults: TeamVaults
    private let service: any TeamVaultsService
    private let makeKeys: (TeamKeysTeam) -> TeamKeysModel
    private let stepUp: StepUpRetry
    private let countUnsent: (String) -> Int?
    private var changeObserver: AnyCancellable?
    private var pausedObserver: AnyCancellable?
    // The Owner the note asks this person to compare, while that sheet is open.
    private var ownerAsked: VaultPersonInfo?
    private var generation = 0
    private var keyGeneration = 0

    init(
        vaultID: String,
        team: VaultTeam,
        vaults: TeamVaults,
        changes: AnyPublisher<Void, Never>,
        stepUp: StepUpRetry = .live,
        countUnsent: @escaping (String) -> Int? = { TeamLibrary.shared.unsentCount(in: $0) },
        makeKeys: @escaping (TeamKeysTeam) -> TeamKeysModel = { TeamKeysModel(team: $0) }
    ) {
        self.vaultID = vaultID
        self.team = team
        self.vaults = vaults
        service = vaults.service
        self.stepUp = stepUp
        self.countUnsent = countUnsent
        self.makeKeys = makeKeys
        isPaused = vaults.isPaused(team.id)
        pausedObserver = vaults.$pausedTeams.dropFirst().receive(on: DispatchQueue.main).sink { [weak self] _ in
            self?.readPaused()
        }
        changeObserver = changes.sink { [weak self] _ in
            Task { @MainActor [weak self] in await self?.load() }
        }
    }

    convenience init(vaultID: String, team: VaultTeam) {
        let host = SyncEngineHost.shared
        self.init(
            vaultID: vaultID,
            team: team,
            vaults: .shared,
            changes: host.statusChanges.merge(with: host.keyChanges).eraseToAnyPublisher()
        )
    }

    // MARK: - What this person may do

    var role: TeamRoleTag? { vault?.role }

    var manages: Bool { role == .owner || role == .admin }

    // A role stays without a seat, and the vault is closed all the same.
    var hasSeat: Bool { vault?.people.first(where: \.person.isSelf)?.hasSeat ?? true }

    var takesChanges: Bool { manages && hasSeat && !isPaused }

    // Nil while the edits can't be read.
    var unsentCount: Int? { countUnsent(vaultID) }

    // The list is the team's and the key the vault's, so either can fail alone; one failure shows at a time.
    var keysFailure: String? { loadFailure == nil ? keys?.loadFailure : nil }

    var canLeave: Bool { role != nil && role != .owner }

    var owner: VaultPersonInfo? { vault?.people.first { $0.role == .owner }?.person }

    // This device knows they have keys, so a server that says they never set any up is wrong.
    func waitsForKeys(of account: String) -> Bool {
        guard case .starting(.ownerKeys(let owner))? = keyState else { return false }
        return owner.account == account
    }

    // A first vault's roles are the ones people have in the team, which change on the web.
    func canChangeRole(of member: VaultMemberInfo) -> Bool {
        takesChanges && vault?.isFirst == false && member.hasSeat && member.role != .owner && !member.person.isSelf
    }

    func canRemove(_ member: VaultMemberInfo) -> Bool {
        manages && member.role != .owner && !member.person.isSelf
    }

    var knowsPeople: Bool { vaults.knowsPeople(of: team.id) }

    var candidates: [TeamPerson] {
        let inIt = Set(vault?.people.map(\.person.account) ?? [])
        return vaults.people(of: team.id).filter { !inIt.contains($0.person.account) }
    }

    // Once the plan ended no key is made. Confirming someone and changing a key protect what is there, so they stay.
    var note: VaultKeyNote? {
        guard var note = keyNote else { return nil }
        if isPaused, note.action == .start || note.action == .createTeamKeys {
            note.action = nil
        }
        return note
    }

    private var keyNote: VaultKeyNote? {
        guard let vault, vault.role != nil, hasSeat else { return nil }
        let reader = VaultKeyReader(vaultName: title, role: vault.role, owner: owner, absence: waitsForWordsOf.flatMap { absence(of: $0) })
        let status = keys?.status
        guard let keyState else {
            return vault.isFirst ? status.flatMap { VaultText.note($0, for: reader, firstVaultOf: team.name) } : nil
        }
        switch keyState {
        case .stopped:
            return status.flatMap { VaultText.note($0, for: reader, firstVaultOf: nil) } ?? VaultText.note(keyState, for: reader)
        case .held:
            // Changes that wait are news to everyone in it, and come before what only holds up whoever is added.
            switch status {
            case .rotationDue?, .rotationWaits?, .updateNeeded?, .newestKeyWaits?:
                return status.flatMap { VaultText.note($0, for: reader, firstVaultOf: nil) }
            default:
                return VaultText.note(keyState, for: reader) ?? ownerNote
            }
        default:
            return VaultText.note(keyState, for: reader)
        }
    }

    // For someone who has the vault's key: while the Owner doesn't, it can go with the people who do (core ADR 0160).
    private var ownerNote: VaultKeyNote? {
        guard let keys, let snapshot = keys.snapshot, snapshot.holder, snapshot.holdersKnown else { return nil }
        guard let owner else { return VaultText.unlistedOwnerNote }
        guard !owner.isSelf, let member = snapshot.member(owner.account), !member.isHolder else { return nil }
        let compares = keys.canWrapCurrentVersion && member.status != .noKeys && member.status != .updateNeeded
        return VaultText.ownerCantOpenNote(owner, action: compares ? .compare(owner, keysChanged: member.status == .alert) : nil)
    }

    private var waitsForWordsOf: VaultPersonInfo? {
        switch keyState {
        case .keysChanged(let person), .wordsDiffer(let person),
             .unconfirmed(.settleAlert(let person)), .refused(.settleAlert(let person)):
            return person
        case .held(let newcomers):
            if let newest = keys?.snapshot?.newestKeyWait { return newest.person }
            guard case .settleAlert(let person)? = newcomers else { return nil }
            return person
        default:
            return keys?.snapshot?.newestKeyWait?.person
        }
    }

    // Nil for whoever is still in the vault. The Owner opens every vault, listed or not.
    func absence(of person: VaultPersonInfo) -> TeamAbsence? {
        guard let vault, !person.isSelf, !vault.people.contains(where: { $0.person.account == person.account }) else { return nil }
        guard let found = vaults.people(of: team.id).first(where: { $0.person.account == person.account }) else {
            return knowsPeople ? .team : .vault
        }
        return found.role == .owner ? nil : .vault
    }

    func askToCompare(_ person: VaultPersonInfo, keysChanged: Bool) async {
        guard let keys else { return }
        // Read at the click: the key can wait for something else by the time the sheet opens.
        let asks = isOwnerToCompare(person.account)
        guard let absence = absence(of: person) else {
            let member = keys.snapshot?.member(person.account) ?? memberKeys(of: person, status: .awaitingConfirmation)
            let isChange = member.status == .alert || (keysChanged && member.status != .wordsDiffer)
            // Under the name the words are compared for, which is the one the core keeps.
            ownerAsked = asks ? VaultPersonInfo(account: member.account, name: member.name, email: member.email, isSelf: false) : nil
            keys.sheet = isChange ? .keyChange(member) : .confirm(member)
            return
        }
        // No list has their status any more, and only the core knows whether other keys are on offer. The sheet meets the
        // same failure and says it.
        var isChange = keysChanged
        if !isChange {
            isChange = (try? await keys.service.accountKeyChange(account: person.account, shownAs: person.shownAs)) != nil
        }
        guard keys === self.keys, keys.sheet == nil else { return }
        var member = memberKeys(of: person, status: isChange ? .alert : .wordsDiffer)
        member.absence = absence
        // The sheet says that comparing gives them no key.
        ownerAsked = nil
        keys.sheet = isChange ? .keyChange(member) : .confirm(member)
    }

    // The team's keys can come after the vault's list, and the words are read by account.
    private func memberKeys(of person: VaultPersonInfo, status: MemberKeyStatusTag) -> TeamMemberKeys {
        TeamMemberKeys(
            account: person.account,
            name: person.name,
            email: person.email,
            isYou: person.isSelf,
            role: vault?.people.first { $0.person.account == person.account }?.role ?? .member,
            status: status,
            isHolder: false
        )
    }

    // The vault's key hangs on this person's new keys, so they are compared, never only accepted.
    func mustCompare(_ account: String) -> Bool {
        switch keyState {
        case .keysChanged(let person), .starting(.ownerKeysChanged(let person)): person.account == account
        default: keys?.mustCompare(account) == true
        }
    }

    var canRename: Bool {
        let typed = trimmedName
        return takesChanges && work == nil && !typed.isEmpty && typed != vault?.name && typed.unicodeScalars.count <= VaultDraft.nameLimit
    }

    private var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    // MARK: - Reading

    func load() async {
        guard !isGone else { return }
        generation += 1
        let current = generation
        readPaused()
        do {
            let list = try await vaults.load(team.id)
            guard current == generation else { return }
            let found = list?.vaults.first { $0.id == vaultID }
            loadFailure = nil
            show(found, title: VaultTitles.of(list?.vaults ?? [])[vaultID])
        } catch {
            guard current == generation else { return }
            loadFailure = VaultText.failure(error)
        }
        hasLoaded = true
        await loadKey()
    }

    // Apart from the list, which asks the server, so a comparison made offline shows at once.
    private func loadKey() async {
        guard let vault, vault.role != nil else { return }
        keyGeneration += 1
        let current = keyGeneration
        do {
            let state = try await service.vaultKey(vault: vaultID)
            guard current == keyGeneration else { return }
            keyState = state
        } catch {
            guard current == keyGeneration else { return }
            Self.logger.error("Could not read a vault's key: \(error.publicLogShape, privacy: .public)")
            loadFailure = VaultText.failure(error)
        }
        await keys?.load()
    }

    private func readPaused() {
        let paused = vaults.isPaused(team.id)
        if paused != isPaused { isPaused = paused }
    }

    private func show(_ found: VaultInfo?, title: String?) {
        guard let found else {
            // It was here before, so someone deleted it or took this person out.
            if vault != nil { isGone = true }
            return
        }
        if name.isEmpty || name == vault?.name {
            name = found.name
        }
        let title = title ?? found.name
        let isNew = vault?.role != found.role || self.title != title || vault == nil
        vault = found
        self.title = title
        guard isNew else { return }
        keys = found.role.map { role in
            let keys = makeKeys(TeamKeysTeam(id: found.id, name: title, role: role, vaultOf: team.name))
            keys.reload = { [weak self] in await self?.loadKey() }
            return keys
        }
        if found.role == nil {
            keyGeneration += 1
            keyState = nil
        }
    }

    // MARK: - Changing

    func rename() async {
        guard canRename, vault != nil else { return }
        let typed = trimmedName
        let renamed = await perform(
            .renaming,
            failureTitle: String(format: String(localized: "Couldn't Rename “%@”"), title),
            naming: true
        ) { [service, vaultID] in
            try await service.renameVault(vault: vaultID, name: typed)
        }
        // The server drops what a name can't hold, so the list's own spelling shows.
        if renamed, let kept = self.vault?.name { name = kept }
    }

    func setRole(_ role: TeamRoleTag, of member: VaultMemberInfo) async {
        guard canChangeRole(of: member), member.role != role else { return }
        let person = VaultText.name(member.person)
        await perform(
            .changingRole(member.person.account),
            failureTitle: String(format: String(localized: "Couldn't Change What %@ Can Do"), person),
            person: person
        ) { [service, vaultID] in
            _ = try await service.putVaultPerson(vault: vaultID, person: member.person, role: role)
        }
    }

    // True once everyone is in it. Whoever the server refused stays in the sheet, with why.
    func add(_ draft: VaultDraft) async -> Bool {
        guard work == nil else { return false }
        work = .adding
        defer { work = nil }
        let refused = await draft.putPeople(in: vaultID, through: service)
        await load()
        draft.readTeamRoles(from: candidates)
        return refused == nil
    }

    // Asks what may be lost before the question shows, as `askToLeave` does. No answer, no question.
    func askToRemove(_ member: VaultMemberInfo) async {
        guard work == nil, canRemove(member) else { return }
        work = .removing(member.person.account)
        defer { work = nil }
        do {
            let risk = try await service.removalRisk(vault: vaultID, account: member.person.account)
            pendingRemoval = Removal(member: member, risk: risk)
        } catch {
            let person = VaultText.name(member.person)
            show(error, title: String(format: String(localized: "Couldn't Remove %@"), person), person: person)
        }
    }

    func remove(_ removal: Removal) async {
        let member = removal.member
        let person = VaultText.name(member.person)
        var isAtRisk = false
        await perform(
            .removing(member.person.account),
            failureTitle: String(format: String(localized: "Couldn't Remove %@"), person),
            person: person
        ) { [service, vaultID] in
            do {
                try await service.removeVaultPerson(vault: vaultID, account: member.person.account, knowing: removal.risk != nil)
            } catch where Self.isKeyAtRisk(error) {
                isAtRisk = true
            }
        }
        // It came up after the question, so the person reads the warning first.
        if isAtRisk {
            await askToRemove(member)
        }
    }

    private static func isKeyAtRisk(_ error: any Error) -> Bool {
        guard case .Failed(let info) = error as? CoreError else { return false }
        return info.code == "sync.vault_key_at_risk"
    }

    // Asks what would be lost before the question shows, so the question is true.
    func askToLeave() async {
        guard work == nil, canLeave else { return }
        work = .leaving
        defer { work = nil }
        do {
            let isOnlyHolder = try await service.onlyThisAccountHasVaultKey(vault: vaultID)
            pendingLeave = Leaving(unsent: unsentCount, isOnlyHolder: isOnlyHolder)
        } catch {
            show(error, title: leaveFailureTitle)
        }
    }

    func leave(_ leaving: Leaving) async {
        guard let account = vault?.people.first(where: \.person.isSelf)?.person.account else { return }
        var isAtRisk = false
        await end(.leaving, failureTitle: leaveFailureTitle) { [service, vaultID] in
            do {
                try await service.removeVaultPerson(vault: vaultID, account: account, knowing: leaving.isOnlyHolder)
                return true
            } catch where Self.isKeyAtRisk(error) {
                isAtRisk = true
                return false
            }
        }
        if isAtRisk {
            await askToLeave()
        }
    }

    func delete() async {
        let title = String(format: String(localized: "Couldn't Delete “%@”"), vault?.name ?? "")
        await end(.deleting, failureTitle: title) { [service, vaultID, stepUp] in
            try await stepUp.run { try await service.deleteVault(vault: vaultID) }
            return true
        }
    }

    func startKey() async { await startKey(owner: owner) }

    private func startKey(owner: VaultPersonInfo?) async {
        await perform(.startingKey, failureTitle: String(localized: "Couldn't Create the Vault's Key")) { [service, vaultID] in
            _ = try await service.requestVaultKey(vault: vaultID, owner: owner)
        }
    }

    // Only the note says who owns the vault, so words compared from anywhere else don't start its key (core ADR 0160).
    private func isOwnerToCompare(_ account: String) -> Bool {
        switch keyState {
        case .starting(.compareOwner(let owner)), .starting(.ownerKeysChanged(let owner)), .starting(.ownerWordsDiffer(let owner)):
            owner.account == account
        default:
            false
        }
    }

    func endComparison() { ownerAsked = nil }

    func wordsMatched(_ account: String) async {
        guard let asked = ownerAsked, asked.account == account else { return }
        ownerAsked = nil
        // An ended plan makes no key.
        guard !isPaused else { return }
        // Whom the person just compared, since the list may name another Owner by now.
        await startKey(owner: asked)
    }

    private var leaveFailureTitle: String {
        String(format: String(localized: "Couldn't Leave “%@”"), vault?.name ?? "")
    }

    // What was never sent stays in the core, and the Teams page lists it until the person discards it.
    private func end(_ work: Work, failureTitle: String, _ call: () async throws -> Bool) async {
        guard self.work == nil else { return }
        self.work = work
        defer { self.work = nil }
        do {
            guard try await call() else { return }
        } catch {
            show(error, title: failureTitle)
            await load()
            return
        }
        isGone = true
        _ = try? await vaults.load(team.id)
    }

    @discardableResult
    private func perform(
        _ work: Work,
        failureTitle: String,
        person: String? = nil,
        naming: Bool = false,
        _ call: () async throws -> Void
    ) async -> Bool {
        guard self.work == nil else { return false }
        self.work = work
        defer { self.work = nil }
        var succeeded = false
        do {
            try await call()
            succeeded = true
        } catch {
            show(error, title: failureTitle, person: person, naming: naming)
        }
        await load()
        return succeeded
    }

    private func show(_ error: any Error, title: String, person: String? = nil, naming: Bool = false) {
        guard let message = VaultText.failure(error, person: person, naming: naming) else { return }
        failure = AccountActionFailure(title: title, message: message)
    }
}
