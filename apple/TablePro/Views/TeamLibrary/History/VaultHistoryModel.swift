//
//  VaultHistoryModel.swift
//  TablePro
//

import Combine
import Foundation

// A whole vault's history: whether there is one, and clearing it.
@MainActor
internal final class VaultHistoryModel: ObservableObject {
    @Published private(set) var access: ItemHistoryAccess?
    @Published private(set) var isClearing = false
    @Published private(set) var outcome: String?
    @Published private(set) var problem: ItemHistoryProblem?

    let vaultID: String
    private let library: TeamLibrary
    private var observer: AnyCancellable?
    // The vault in the sign-in that was asked about it, so a later one never answers.
    private var asked: TeamLibraryDestination?

    init(vaultID: String, library: TeamLibrary = .shared) {
        self.vaultID = vaultID
        self.library = library
        access = library.historyAccess(of: vaultID)
        observer = library.$history.combineLatest(library.$editableTeamIDs)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.readAccess() }
    }

    var vaultName: String {
        library.teamName(of: vaultID).map(TeamLibraryConflictText.name) ?? String(localized: "the vault")
    }

    func ask() {
        asked = library.destination(vaultID)
    }

    func clear() async {
        guard let asked, access?.canClearVault == true, !isClearing else { return }
        self.asked = nil
        isClearing = true
        outcome = nil
        problem = nil
        defer { isClearing = false }
        do {
            try await library.clearHistory(of: nil, in: asked)
            outcome = ItemHistoryPresentation.cleared
        } catch {
            problem = ItemHistoryPresentation.problem(error)
            if problem?.step == .accessAgain {
                await library.refresh()
            }
        }
    }

    private func readAccess() {
        let access = library.historyAccess(of: vaultID)
        guard access != self.access else { return }
        self.access = access
    }
}
