//
//  QueryContainerRebinding.swift
//  TablePro
//

import Foundation

internal enum QueryContainerRebinding {
    internal enum Route: Equatable {
        case rebindTab(UUID)
        case browse
    }

    // A query tab carries the container its SQL runs in, so picking one in the activity area moves the tab with it.
    // Every other tab, the other dimension and a reconnecting database switch move the window instead.
    internal static func route(
        picking target: ContainerSwitchTarget,
        selectedTab: (id: UUID, type: TabType)?,
        anchorTarget: ContainerSwitchTarget?,
        reconnectsOnDatabaseSwitch: Bool
    ) -> Route {
        guard let selectedTab, selectedTab.type == .query, target == anchorTarget else { return .browse }
        if target == .database, reconnectsOnDatabaseSwitch { return .browse }
        return .rebindTab(selectedTab.id)
    }

    // On an engine whose entries are databases the schema goes with the old database: a schema only means
    // something inside the database that holds it. On one whose entries are schemas the database stays.
    internal static func rebind(
        _ context: inout TabTableContext,
        to container: String,
        target: ContainerSwitchTarget?
    ) {
        switch target {
        case .database:
            context.databaseName = container
            context.schemaName = nil
        case .schema:
            context.schemaName = container
        case nil:
            break
        }
    }
}
