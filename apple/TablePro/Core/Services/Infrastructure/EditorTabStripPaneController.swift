//
//  EditorTabStripPaneController.swift
//  TablePro
//

import AppKit
import Combine

@MainActor
internal final class EditorTabStripPaneController: NSViewController {
    internal let stripView = EditorTabStripView()

    private var subscriptions: Set<AnyCancellable> = []
    private var execution: TabExecutionObservation?
    // The last applied snapshot, so a wake that changed none of the ids, titles, selection or busy set
    // it reads rebuilds nothing. `onMainActorChange` already coalesces the wakes to one per turn.
    private var lastStripSnapshot: [EditorTabItem]?

    override internal func loadView() {
        view = stripView
        preferredContentSize = CGSize(width: 0, height: EditorTabStripLayout.bandHeight)
    }

    internal func bind(
        tabManager: QueryTabManager,
        execution: TabExecutionObservation,
        target: ContainerSwitchTarget?,
        commands: EditorTabCommands
    ) {
        subscriptions.removeAll()
        self.execution = execution
        stripView.commands = commands

        let refresh = { [weak self, weak tabManager, weak execution] in
            guard let self, let tabManager, let execution else { return }
            let snapshot = EditorTabStripSnapshot.items(
                tabs: tabManager.visibleTabs,
                selectedId: tabManager.selectedTab?.id,
                target: target,
                isBusy: { execution.isBusy($0) }
            )
            guard snapshot != self.lastStripSnapshot else { return }
            self.lastStripSnapshot = snapshot
            self.stripView.apply(snapshot)
            TabInvalidationSignposts.shared.record(.tabStripRefresh)
        }
        tabManager.onMainActorChange(refresh).store(in: &subscriptions)
        execution.onMainActorChange(refresh).store(in: &subscriptions)
        refresh()
    }

    internal func unbind() {
        subscriptions.removeAll()
        execution = nil
        stripView.commands = nil
        lastStripSnapshot = nil
        stripView.apply([])
    }

    internal func teardown() {
        unbind()
        view.removeFromSuperview()
        removeFromParent()
    }
}
