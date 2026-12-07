//
//  MainContentCommandActions+Switchers.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit

internal extension MainContentCommandActions {
    func openDatabaseSwitcher() {
        openScopeSwitcher(nil)
    }

    // The one way into the container chooser, so every entry takes the same session gate. `nil` is the engine's
    // primary container.
    func openScopeSwitcher(_ target: ContainerSwitchTarget?) {
        guard let coordinator, canSwitchContainer(target, on: coordinator) else { return }
        presentDatabaseSwitcher(on: coordinator, target: target)
    }

    private func canSwitchContainer(
        _ target: ContainerSwitchTarget?,
        on coordinator: MainContentCoordinator
    ) -> Bool {
        let type = coordinator.connection.type
        guard MainWindowToolbar.hasLiveSession(coordinator.toolbarState.connectionState) else { return false }
        guard PluginManager.shared.connectionMode(for: type) != .fileBased else { return false }
        guard let target else { return PluginManager.shared.supportsContainerSwitching(for: type) }
        return PluginManager.shared.switchableContainers(for: type).contains(target)
    }

    func openQuickSwitcher() {
        coordinator?.showQuickSwitcher()
    }

    func showColumnJump() {
        guard canJumpToColumn else { return }
        coordinator?.showColumnJump()
    }

    // A window command wherever it is invoked from, so the window presents it.
    func openConnectionSwitcher() {
        coordinator?.splitViewController?.openConnectionSwitcher()
    }

    func dismissScopeSwitcher() {
        coordinator?.switcherPresenter?.dismiss()
    }

    // Anchored on the toolbar's activity area, which holds the menus that open it.
    private func presentDatabaseSwitcher(on coordinator: MainContentCoordinator, target: ContainerSwitchTarget?) {
        coordinator.switcherPresenter?.present(
            from: coordinator.contentWindow,
            anchoredTo: MainWindowToolbar.activity,
            hiddenBy: coordinator.splitViewController?.toolbarOwner?.visibility,
            subject: .container(target),
            contentSize: DatabaseSwitcherPopover.contentSize
        ) { dismiss in
            DatabaseSwitcherPopoverHost(coordinator: coordinator, target: target, dismiss: dismiss)
        }
    }
}
