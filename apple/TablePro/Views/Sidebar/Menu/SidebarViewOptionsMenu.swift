import Foundation
import TableProPluginKit

// The navigator's options menu, and its fallback on the empty-area menu, read this one list. Icons and row size
// live in Settings > General only.
internal enum SidebarViewOptionsMenu {
    internal static var title: String {
        String(localized: "View Options")
    }

    // Nil when the engine has no databases or schemas to list beside the browsed one.
    internal struct ContainerOption: Equatable {
        let groupingStrategy: GroupingStrategy
        let isOn: Bool

        var title: String {
            groupingStrategy == .hierarchicalSchema
                ? String(localized: "Show All Schemas")
                : String(localized: "Show All Databases")
        }

        @MainActor
        static func resolve(
            databaseType: DatabaseType,
            sidebarState: SharedSidebarState
        ) -> ContainerOption? {
            let grouping = PluginManager.shared.databaseGroupingStrategy(for: databaseType)
            guard grouping == .hierarchicalSchema || PluginManager.shared.supportsDatabaseTree(for: databaseType) else {
                return nil
            }
            return ContainerOption(
                groupingStrategy: grouping,
                isOn: sidebarState.showsAllContainers(groupingStrategy: grouping)
            )
        }
    }

    internal static func sections(_ context: DatabaseTreeMenuContext) -> [DatabaseTreeMenuSection] {
        sections(
            showObjectComments: context.showObjectComments,
            showSystemContainers: context.showSystemContainers,
            showPartitions: context.showPartitions,
            showRowCounts: context.showRowCounts,
            containers: context.containerOption
        )
    }

    internal static func sections(
        showObjectComments: Bool,
        showSystemContainers: Bool,
        showPartitions: Bool,
        showRowCounts: Bool,
        containers: ContainerOption?
    ) -> [DatabaseTreeMenuSection] {
        var sections = [
            DatabaseTreeMenuSection([
                .command(SidebarMenuEntry(
                    title: String(localized: "Show Comments"),
                    command: .toggleObjectComments,
                    isOn: showObjectComments
                )),
                .command(SidebarMenuEntry(
                    title: String(localized: "Show System Objects"),
                    command: .toggleSystemContainers,
                    isOn: showSystemContainers
                )),
                .command(SidebarMenuEntry(
                    title: String(localized: "Show Partitions"),
                    command: .togglePartitions,
                    isOn: showPartitions
                )),
                .command(SidebarMenuEntry(
                    title: String(localized: "Show Row Counts"),
                    command: .toggleRowCounts,
                    isOn: showRowCounts
                ))
            ])
        ]
        if let containers {
            sections.append(DatabaseTreeMenuSection([
                .command(SidebarMenuEntry(
                    title: containers.title,
                    command: .toggleShowAllContainers,
                    isOn: containers.isOn
                ))
            ]))
        }
        return sections
    }

    // Returns false for a command that is not an app-wide option, so the tree's dispatch can hand every command here
    // first. Show All Databases is per connection, so its menu's owner applies it.
    @MainActor
    internal static func apply(_ command: SidebarMenuCommand) -> Bool {
        switch command {
        case .toggleObjectIcons:
            AppSettingsManager.shared.general.showObjectIcons.toggle()
        case .toggleObjectComments:
            AppSettingsManager.shared.general.showObjectComments.toggle()
        case .toggleSystemContainers:
            AppSettingsManager.shared.general.showSystemContainers.toggle()
        case .togglePartitions:
            AppSettingsManager.shared.general.showPartitions.toggle()
        case .toggleRowCounts:
            AppSettingsManager.shared.general.showRowCounts.toggle()
        case .setRowSize(let size):
            AppSettingsManager.shared.general.sidebarRowSize = size
        default:
            return false
        }
        return true
    }

    @MainActor
    internal static func apply(
        _ command: SidebarMenuCommand,
        sidebarState: SharedSidebarState?,
        databaseType: DatabaseType?
    ) -> Bool {
        guard case .toggleShowAllContainers = command else { return apply(command) }
        guard let sidebarState, let databaseType else { return true }
        let grouping = PluginManager.shared.databaseGroupingStrategy(for: databaseType)
        sidebarState.setShowsAllContainers(
            !sidebarState.showsAllContainers(groupingStrategy: grouping),
            groupingStrategy: grouping
        )
        return true
    }

    @MainActor
    internal static func currentSections(containers: ContainerOption?) -> [DatabaseTreeMenuSection] {
        let settings = AppSettingsManager.shared.general
        return sections(
            showObjectComments: settings.showObjectComments,
            showSystemContainers: settings.showSystemContainers,
            showPartitions: settings.showPartitions,
            showRowCounts: settings.showRowCounts,
            containers: containers
        )
    }
}
