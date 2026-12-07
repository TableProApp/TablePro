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

    // A query tab carries the database and schema its SQL runs in, and the activity area names them, so a pick in
    // either moves the tab. A database the session reconnects to switch runs the tab on a connection of its own.
    // Every other tab moves the window.
    internal static func route(
        picking target: ContainerSwitchTarget,
        selectedTab: (id: UUID, type: TabType)?,
        switchable: [ContainerSwitchTarget]
    ) -> Route {
        guard let selectedTab, selectedTab.type == .query, switchable.contains(target) else { return .browse }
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
