import Foundation

extension MainContentCommandActions {
    var showAllContainersOption: SidebarViewOptionsMenu.ContainerOption? {
        guard let connection = coordinator?.connection else { return nil }
        return SidebarViewOptionsMenu.ContainerOption.resolve(
            databaseType: connection.type,
            sidebarState: SharedSidebarState.forConnection(connection.id)
        )
    }

    // Built when the Add menu opens, so the driver probes stay off the redraw path.
    func sidebarCreationSections() -> [DatabaseTreeMenuSection] {
        guard let coordinator else { return [] }
        let connection = coordinator.connection
        let grouping = PluginManager.shared.databaseGroupingStrategy(for: connection.type)
        let shape = SidebarRootShapeResolver.resolve(
            groupingStrategy: grouping,
            showsAllContainers: SharedSidebarState.forConnection(connection.id).showsAllContainers(groupingStrategy: grouping),
            supportsDatabaseTree: PluginManager.shared.supportsDatabaseTree(for: connection.type)
        )
        let database = coordinator.browseDatabaseName
        return DatabaseTreeMenuSpec.creationSections(
            SidebarCreationFacts.resolve(
                connectionId: connection.id,
                databaseType: connection.type,
                offersBrowsedFolders: shape == .flat,
                activeDatabase: database.isEmpty ? nil : database
            ),
            hidesDatabaseWrites: false
        )
    }

    func toggleShowAllContainers() {
        guard let connection = coordinator?.connection else { return }
        _ = SidebarViewOptionsMenu.apply(
            .toggleShowAllContainers,
            sidebarState: SharedSidebarState.forConnection(connection.id),
            databaseType: connection.type
        )
    }
}
