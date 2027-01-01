//
//  ItemHistoryModel.swift
//  TablePro
//

import Combine
import Foundation
import TableProFFI

// Bound to the sign-in in front when it was opened, as a publish is.
internal struct ItemHistoryTarget: Identifiable {
    let vault: TeamLibraryDestination
    let item: TeamLibraryItemRef
    let name: String?

    var id: String { "\(vault.teamID)/\(item.kind)/\(item.id)" }
}

extension TeamLibrary {
    func historyTarget(_ item: TeamLibraryItemRef, in vaultID: String, name: String?) -> ItemHistoryTarget {
        ItemHistoryTarget(vault: destination(vaultID), item: item, name: name.map(TeamLibraryConflictText.name))
    }
}

// What a restore asks, as it stood when it was asked.
internal struct RestoreQuestion: Identifiable {
    let version: ItemVersionInfo
    let read: ItemHistoryRead
    // Of a connection alone: every setting the version has, whether it changes or not.
    let rows: [SyncApprovalItem.Row]
    let notes: [String]

    var id: UInt64 { version.version }
}

// One item's earlier versions, and what this person may do with them (core ADR 0161).
@MainActor
internal final class ItemHistoryModel: ObservableObject {
    enum Work: Equatable {
        case loading
        case restoring
        case clearing
    }

    @Published private(set) var read: ItemHistoryRead?
    @Published private(set) var access: ItemHistoryAccess?
    @Published private(set) var work: Work?
    @Published private(set) var problem: ItemHistoryProblem?
    // The versions shown are from before the last try to read them.
    @Published private(set) var missedRead = false
    // Its sign-in ended or the vault is gone, so nothing of it may stay on screen.
    @Published private(set) var isOver = false
    // How the last restore or clear ended.
    @Published private(set) var outcome: String?
    @Published private(set) var waiting: [RecordApprovalInfo] = []
    @Published var selection: UInt64?
    @Published var showsConflicts = false

    let target: ItemHistoryTarget
    let vaultName: String
    private let library: TeamLibrary
    private let lookup: SyncApprovalLookup
    private let readApprovals: @MainActor () async -> [RecordApprovalInfo]
    private var observer: AnyCancellable?

    init(
        target: ItemHistoryTarget,
        library: TeamLibrary = .shared,
        lookup: SyncApprovalLookup = .live,
        readApprovals: @escaping @MainActor () async -> [RecordApprovalInfo] = {
            await SyncApprovalsModel.shared.refresh()
            return SyncApprovalsModel.shared.records
        }
    ) {
        self.target = target
        self.library = library
        self.lookup = lookup
        self.readApprovals = readApprovals
        vaultName = library.teamName(of: target.vault.teamID).map(TeamLibraryConflictText.name) ?? String(localized: "the vault")
        access = library.historyAccess(of: target.vault.teamID)
        observer = library.$history.combineLatest(library.$editableTeamIDs, library.$vaultScopes)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.readAccess() }
    }

    var history: ItemHistoryInfo? { read?.info }

    var versions: [ItemVersionInfo] { history?.versions ?? [] }

    var selected: ItemVersionInfo? { versions.first { $0.version == selection } }

    var isDeleted: Bool { history != nil && history?.current == nil }

    var name: String {
        ItemHistoryPresentation.name(of: history?.current)
            ?? target.name
            ?? versions.lazy.compactMap { ItemHistoryPresentation.name(of: $0.item) }.first
            ?? ItemHistoryPresentation.kindName(target.item.kind)
    }

    private var isOnThisMac: Bool {
        library.content.connections.contains {
            $0.teamID == target.vault.teamID && $0.id == target.item.id.lowercased()
        }
    }

    func isCurrent(_ version: ItemVersionInfo) -> Bool {
        read.map { ItemHistoryPresentation.isCurrent(version, in: $0) } ?? false
    }

    func canRestore(_ version: ItemVersionInfo) -> Bool {
        access?.canRestore == true && work == nil && version.state == .readable && version.digest != nil && !isCurrent(version)
    }

    var canClear: Bool { access?.canClear == true && work == nil && !versions.isEmpty }

    // Nil where Restore is off.
    func question(about version: ItemVersionInfo) -> RestoreQuestion? {
        guard let read, canRestore(version) else { return nil }
        return RestoreQuestion(
            version: version,
            read: read,
            rows: version.item?.kind == .connection ? rows(of: version, everyField: true) : [],
            notes: ItemHistoryPresentation.notes(version, in: read, vaultID: target.vault.teamID, waiting: waiting)
        )
    }

    func rows(of version: ItemVersionInfo, everyField: Bool = false) -> [SyncApprovalItem.Row] {
        guard let item = version.item else { return [] }
        let content = library.content
        let vaultID = target.vault.teamID
        return ItemHistoryPresentation.rows(
            item,
            current: history?.current,
            isOnThisMac: isOnThisMac,
            lookup: lookup,
            everyField: everyField
        ) { kind, id in
            switch kind {
            case .folder: content.folders.first { $0.teamID == vaultID && $0.id == id.lowercased() }?.name
            case .connection: content.connections.first { $0.teamID == vaultID && $0.id == id.lowercased() }?.connection.name
            case .query: nil
            }
        }
    }

    func showsWhole(_ version: ItemVersionInfo) -> Bool {
        version.item.map { ItemHistoryPresentation.showsWhole($0, current: history?.current, isOnThisMac: isOnThisMac) } ?? true
    }

    // MARK: - Calls

    func load() async {
        guard work == nil else { return }
        problem = nil
        await readVersions()
    }

    // Read once more first: once the vault's copy isn't the one the person was asked about, nothing is restored and they
    // look again.
    func restore(_ question: RestoreQuestion) async {
        // Not `canRestore`: it can end while the question is open, and the person is told so below.
        guard work == nil, let digest = question.version.digest else { return }
        begin(.restoring)
        do {
            let now = try await library.versions(of: target.item, in: target.vault)
            await library.refresh()
            let refusal = library.restoreRefusal(in: target.vault.teamID).map { ItemHistoryPresentation.problem($0) }
            let moved = ItemHistoryPresentation.moved(from: question.read, to: now, digest: digest)
            if let stop = refusal ?? (moved ? ItemHistoryPresentation.changed : nil) {
                problem = stop
                await show(now)
                work = nil
                return
            }
            let result = try await library.restore(
                target.item, digest: digest, currentDigest: question.read.info.currentDigest, in: target.vault
            )
            outcome = ItemHistoryPresentation.outcome(of: result)
            if case .conflicts = result {
                problem = ItemHistoryProblem(text: TeamKeysFailureText.message(code: "sync.team_library.in_conflict"), step: .conflict)
                showsConflicts = true
            }
        } catch {
            problem = ItemHistoryPresentation.problem(error)
        }
        await readAgain()
    }

    func clear() async {
        guard canClear else { return }
        begin(.clearing)
        do {
            try await library.clearHistory(of: target.item, in: target.vault)
            outcome = ItemHistoryPresentation.cleared
        } catch {
            problem = ItemHistoryPresentation.problem(error)
        }
        await readAgain()
    }

    private func begin(_ next: Work) {
        work = next
        problem = nil
        outcome = nil
    }

    private func readAgain() async {
        work = nil
        if problem?.step == .accessAgain {
            await library.refresh()
        }
        guard problem?.step != .accessAgain else { return }
        await readVersions()
    }

    private func readVersions() async {
        work = .loading
        defer { work = nil }
        do {
            await show(try await library.versions(of: target.item, in: target.vault))
        } catch {
            missedRead = true
            // Beside how a restore or a clear ended, which holds whether the list loads again or not.
            guard problem == nil else { return }
            problem = ItemHistoryPresentation.problem(error)
            if problem?.step == .accessAgain {
                await library.refresh()
            }
        }
    }

    // A version keeps its number, so the one selected stays selected under a new one on top.
    private func show(_ found: ItemHistoryRead) async {
        waiting = await readApprovals()
        read = found
        missedRead = false
        if selected == nil {
            selection = versions.first { !isCurrent($0) }?.version ?? versions.first?.version
        }
    }

    private func readAccess() {
        if !isOver, !library.isOpen(target.vault) {
            isOver = true
        }
        let access = library.historyAccess(of: target.vault.teamID)
        guard access != self.access else { return }
        self.access = access
    }
}
