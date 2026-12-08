import AppKit

extension MainSplitViewController {
    private var navigatorConnectionId: UUID? {
        commandActions?.coordinator?.connectionId
    }

    // Nil while the sidebar is collapsed, so a View menu checkmark never names a navigator nobody can see.
    var selectedNavigator: SidebarNavigator? {
        guard sidebarSplitItem?.isCollapsed == false, let connectionId = navigatorConnectionId else { return nil }
        return SharedSidebarState.forConnection(connectionId).selectedNavigator
    }

    // A Show command never hides, so a second press leaves the sidebar open.
    func revealNavigator(_ navigator: SidebarNavigator) {
        guard let connectionId = navigatorConnectionId else { return }
        SharedSidebarState.forConnection(connectionId).selectedNavigator = navigator
        if sidebarSplitItem?.isCollapsed == true {
            sidebarSplitItem?.animator().isCollapsed = false
        }
    }

    // The navigator bar's pick; the bar drops a press of the navigator already shown.
    func setNavigator(_ navigator: SidebarNavigator) {
        revealNavigator(navigator)
    }

    func fillSidebarCreationMenu(_ menu: NSMenu, for navigator: SidebarNavigator) {
        switch navigator {
        case .objects:
            SidebarCreationMenuBuilder.fill(menu, with: commandActions?.sidebarCreationSections() ?? [])
        case .queries:
            SidebarMenuBuilder.fill(
                menu,
                with: FavoritesMenuSpec.creationSections(),
                target: self,
                action: #selector(performQueriesCreation(_:))
            )
        case .history, .search:
            menu.removeAllItems()
        }
    }

    @objc func performQueriesCreation(_ sender: NSMenuItem) {
        guard let box = sender.representedObject as? SidebarMenuCommandBox<FavoritesMenuCommand>,
              let coordinator = commandActions?.coordinator else { return }
        if case .newQuery = box.command {
            commandActions?.newTab()
            return
        }
        coordinator.queriesViewModel?.performCreation(box.command, coordinator: coordinator)
    }
}
