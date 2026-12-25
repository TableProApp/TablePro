//
//  MainSplitViewController+TrailingPane.swift
//  TablePro
//

import AppKit
import Combine

extension MainSplitViewController: TrailingPaneProxy {
    var trailingPaneCommandContext: TrailingPaneCommandResolver.Context {
        let selected = workspaces.selected
        return TrailingPaneCommandResolver.Context(
            storedSurface: selected?.trailingPaneState?.surface ?? .inspector,
            isPaneOpen: isTrailingPaneOpen,
            isAIEnabled: AppSettingsManager.shared.ai.enabled,
            hasContent: currentPane == .content
        )
    }

    func resolvedTrailingSurface(for workspace: ConnectionWorkspace) -> TrailingPaneSurface {
        TrailingPaneSurfaceResolver.resolve(
            stored: workspace.trailingPaneState?.surface ?? .inspector,
            isAIEnabled: AppSettingsManager.shared.ai.enabled
        )
    }

    var isTrailingPaneOpen: Bool {
        guard let inspectorSplitItem else { return false }
        return !inspectorSplitItem.isCollapsed
    }

    var isInspectorVisible: Bool {
        trailingPaneCommandContext.isShowing(.inspector)
    }

    var isAssistantVisible: Bool {
        trailingPaneCommandContext.isShowing(.assistant)
    }

    // A connection is on screen, whether or not it has finished connecting.
    var hasSelectedWorkspace: Bool {
        workspaces.selected != nil
    }

    var canToggleTrailingPane: Bool {
        TrailingPaneCommandResolver.canTogglePane(trailingPaneCommandContext)
    }

    var canToggleAssistant: Bool {
        TrailingPaneCommandResolver.canToggleAssistant(trailingPaneCommandContext)
    }

    func showInspector() {
        reveal(.inspector)
    }

    func showAssistant() {
        reveal(.assistant)
    }

    func hideTrailingPane() {
        inspectorSplitItem?.animator().isCollapsed = true
        recomputeWindowMinSize()
        syncInspectorVisibility()
    }

    func syncInspectorVisibility() {
        let shown = isInspectorVisible
        let selected = workspaces.selected
        for workspace in workspaces.workspaces {
            workspace.trailingPaneState?.inspector.setOnScreen(shown && workspace === selected)
        }
    }

    func toggleInspector() {
        perform(TrailingPaneCommandResolver.paneToggle(trailingPaneCommandContext))
    }

    func toggleAssistant() {
        guard let effect = TrailingPaneCommandResolver.assistantToggle(trailingPaneCommandContext) else { return }
        perform(effect)
    }

    func revealInspectorForSelection() {
        guard TrailingPaneCommandResolver.revealsForSelection(trailingPaneCommandContext) else { return }
        presentTrailingPane()
    }

    func showSelectedTrailingPane() {
        let selected = workspaces.selected
        followStoredSurface(of: selected?.trailingPaneState)
        defer { syncInspectorVisibility() }
        guard let selected else {
            inspectorPaneHost.show(nil)
            trailingPaneBar.show(nil)
            return
        }
        let surface = resolvedTrailingSurface(for: selected)
        inspectorPaneHost.show(selected.panes.trailingPane(for: surface))
        trailingPaneBar.show(selected.panes.trailingHeader(for: surface))
    }

    private func reveal(_ surface: TrailingPaneSurface) {
        let decision = TrailingPaneCommandResolver.reveal(surface, trailingPaneCommandContext)
        guard decision.opensPane else { return }
        if decision.storesChoice {
            workspaces.selected?.trailingPaneState?.surface = surface
        }
        presentTrailingPane()
    }

    private func presentTrailingPane() {
        rebuildTrailingPanes()
        showSelectedTrailingPane()
        inspectorSplitItem?.animator().isCollapsed = false
        recomputeWindowMinSize()
        syncInspectorVisibility()
    }

    private func perform(_ effect: TrailingPaneCommandResolver.Effect) {
        switch effect {
        case .hide:
            hideTrailingPane()
        case .reveal(let surface):
            reveal(surface)
        }
    }

    private func followStoredSurface(of state: TrailingPaneState?) {
        guard state !== observedTrailingPaneState else { return }
        observedTrailingPaneState = state
        trailingSurfaceCancellable = state?.$surface
            .dropFirst()
            .removeDuplicates()
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.parentStoredSurface()
            }
    }

    private func parentStoredSurface() {
        guard let selected = workspaces.selected else { return }
        let target = selected.panes.trailingPane(for: resolvedTrailingSurface(for: selected))
        guard inspectorPaneHost.shown !== target else { return }
        rebuildTrailingPanes()
        showSelectedTrailingPane()
    }
}

extension MainSplitViewController {
    // An action that had to start a conversation beside a busy one: every window showing the connection follows it.
    func followDisplayedAssistantSession(hosting connectionId: UUID) {
        let hosts = [self] + WindowManager.shared.hostControllers(for: connectionId).filter { $0 !== self }
        for host in hosts {
            host.workspaces.workspace(for: connectionId)?.trailingPaneState?.assistant.followDisplayedSession()
        }
    }
}
