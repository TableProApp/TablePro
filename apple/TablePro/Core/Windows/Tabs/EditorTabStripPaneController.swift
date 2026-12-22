//
//  EditorTabStripPaneController.swift
//  TablePro
//

import AppKit
import Combine

@MainActor
internal final class EditorTabStripPaneController: NSViewController {
    internal let stripView = EditorTabStripView()

    // Whether the bar shows depends on how many tabs there are, so the window hears each change of count.
    internal var onTabCountChange: (() -> Void)?

    private var subscriptions: Set<AnyCancellable> = []
    private var execution: TabExecutionObservation?
    private var pending: TabPendingChangesObservation?
    // The last applied snapshot, so a wake that changed none of the ids, titles, selection or busy set
    // it reads rebuilds nothing. `onMainActorChange` already coalesces the wakes to one per turn.
    private var lastStripSnapshot: [EditorTabItem]?

    override internal func loadView() {
        view = stripView
    }

    internal var tabCount: Int {
        stripView.items.count
    }

    internal func bind(
        tabManager: QueryTabManager,
        execution: TabExecutionObservation,
        pending: TabPendingChangesObservation,
        target: ContainerSwitchTarget?,
        commands: EditorTabCommands
    ) {
        subscriptions.removeAll()
        self.execution = execution
        self.pending = pending
        stripView.commands = commands

        let refresh = { [weak self, weak tabManager, weak execution, weak pending] in
            guard let self, let tabManager, let execution, let pending else { return }
            let snapshot = EditorTabStripSnapshot.items(
                tabs: tabManager.visibleTabs,
                selectedId: tabManager.selectedTab?.id,
                target: target,
                isBusy: { execution.isBusy($0) },
                hasPendingChanges: { pending.hasPendingChanges($0) }
            )
            guard snapshot != self.lastStripSnapshot else { return }
            let countChanged = snapshot.count != self.lastStripSnapshot?.count
            self.lastStripSnapshot = snapshot
            self.stripView.apply(snapshot)
            TabInvalidationSignposts.shared.record(.tabStripRefresh)
            if countChanged { self.onTabCountChange?() }
        }
        tabManager.onMainActorChange(refresh).store(in: &subscriptions)
        execution.onMainActorChange(refresh).store(in: &subscriptions)
        pending.onMainActorChange(refresh).store(in: &subscriptions)
        refresh()
    }

    internal func unbind() {
        subscriptions.removeAll()
        execution = nil
        pending = nil
        stripView.commands = nil
        let hadTabs = lastStripSnapshot?.isEmpty == false
        lastStripSnapshot = nil
        stripView.apply([])
        if hadTabs { onTabCountChange?() }
    }

    internal func teardown() {
        onTabCountChange = nil
        unbind()
        view.removeFromSuperview()
        removeFromParent()
    }
}
