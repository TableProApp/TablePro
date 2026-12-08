//
//  TabPendingChangesObservation.swift
//  TablePro
//

import Combine
import Foundation

// Weak for the same reason as `TabExecutionObservation`. Only the selected tab can gain or lose edits, and the toolbar's
// pending flag follows it; a background tab changes only through its own entry in the tab manager.
@MainActor
internal final class TabPendingChangesObservation: ObservableObject {
    private weak var owner: MainContentCoordinator?
    private var subscription: AnyCancellable?

    internal init(owner: MainContentCoordinator?) {
        self.owner = owner
        subscription = owner?.toolbarState.$hasPendingChanges
            .dropFirst()
            .removeDuplicates()
            .sink { [weak self] _ in self?.objectWillChange.send() }
    }

    // Staged edits and a dirty file, not a scratch tab's text, which comes back on its own.
    internal func hasPendingChanges(_ tab: QueryTab) -> Bool {
        owner?.hasUnsavedWork(in: tab) ?? false
    }
}
