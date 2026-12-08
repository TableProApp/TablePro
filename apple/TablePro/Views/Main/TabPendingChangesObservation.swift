//
//  TabPendingChangesObservation.swift
//  TablePro
//

import Combine
import Foundation

// Weak for the same reason as `TabExecutionObservation`. Only the selected tab can gain or lose edits; a background
// tab changes only through its own entry in the tab manager.
@MainActor
internal final class TabPendingChangesObservation: ObservableObject {
    private weak var owner: MainContentCoordinator?
    private var subscription: AnyCancellable?
    private var shown: (tab: UUID, pending: Bool)?

    internal init(owner: MainContentCoordinator?) {
        self.owner = owner
        guard let owner else { return }
        // Next turn: `@Published` sends before it stores, so reading the work now would see the old value.
        subscription = owner.toolbarState.$hasPendingChanges.dropFirst().map { _ in () }
            .merge(with: owner.unsavedWorkChanged)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in self?.selectedTabMayHaveChanged() }
    }

    private func selectedTabMayHaveChanged() {
        guard let owner, let tab = owner.tabManager.selectedTab else { return }
        let pending = owner.hasUnsavedWork(in: tab)
        guard shown.map({ $0.tab != tab.id || $0.pending != pending }) ?? true else { return }
        shown = (tab.id, pending)
        objectWillChange.send()
    }

    // Staged edits and a dirty file, not a scratch tab's text, which comes back on its own.
    internal func hasPendingChanges(_ tab: QueryTab) -> Bool {
        owner?.hasUnsavedWork(in: tab) ?? false
    }
}
