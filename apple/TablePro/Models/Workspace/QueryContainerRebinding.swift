//
//  QueryContainerRebinding.swift
//  TablePro
//

import Foundation

internal enum QueryContainerRebinding {
    internal enum Route: Equatable {
        case rebindTab(UUID)
        case browse

        internal var tabId: UUID? {
            switch self {
            case .rebindTab(let id): id
            case .browse: nil
            }
        }
    }

    // A query tab carries the database and schema its SQL runs in, and the activity area names them, so a pick moves
    // the tab; the window follows the selected tab's database. Every other tab moves the window.
    // A schema that scopes nothing the tab runs (SQL Server resolves unqualified names in the user's default schema)
    // stays the window's, unless it is the engine's only container.
    internal static func route(
        picking target: ContainerSwitchTarget,
        selectedTab: (id: UUID, type: TabType)?,
        switchable: [ContainerSwitchTarget],
        schemaScopesNames: Bool
    ) -> Route {
        guard let selectedTab, selectedTab.type == .query, switchable.contains(target) else { return .browse }
        let schemaScopesNothing = target == .schema && !schemaScopesNames && switchable.first != .schema
        return schemaScopesNothing ? .browse : .rebindTab(selectedTab.id)
    }

    // Until the window lands in the new database the tab runs on a connection of its own there, whose schema another
    // tab may have set, so where a schema scopes SQL a database move waits for the user's next run.
    internal static func rerunsAtOnce(after target: ContainerSwitchTarget?, schemaScopesNames: Bool) -> Bool {
        !(target == .database && schemaScopesNames)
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
