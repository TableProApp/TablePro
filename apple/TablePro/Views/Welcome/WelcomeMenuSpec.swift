//
//  WelcomeMenuSpec.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary

internal enum WelcomeMenuCommand: Equatable {
    case connect([LibraryRowID])
    case disconnect(UUID)
    case openWithAssistant(UUID)
    case edit(UUID)
    // A Team Library row, edited in the connection form and published back to its team.
    case editTeamConnection(UUID)
    case deleteTeamConnections([UUID])
    case showTeamConnectionHistory(UUID)
    case rename(LibraryRowID)
    case duplicate(UUID)
    case resetSampleDatabase
    case compareAndSync(UUID)
    case setFavorite([UUID], Bool)
    case copyConnectionString(UUID)
    case copyTableProLink(UUID)
    case exportToFile([UUID])
    case publishToTeamCatalog([UUID])
    case publishToTeamLibrary([UUID], teamID: String)
    case resolveTeamLibraryConflicts
    case moveToGroup([UUID], UUID?)
    case moveToNewGroup([UUID])
    case setIncludedInSync([UUID], Bool)
    case deleteConnections([UUID])
    case removeFromRecent([UUID])
    case clearRecent
    case showInFinder(UUID)
    case newSubgroup(UUID)
    case editGroup(UUID)
    case setGroupColor(UUID, ConnectionColor)
    case moveGroup(UUID, UUID?)
    case deleteGroup(UUID)
    case newConnection
    case newGroup
    case importConnections
    case importFromURL
    case importFromApp
    case importFromAWS
    case openProjectFolder
    case vaultSettings(String)
    case newVault(teamID: String?)
    case moveToProject(connectionIds: [UUID], groupIds: [UUID], projectId: UUID?)
}

extension WelcomeMenuCommand: SidebarMenuShortcutProviding {
    internal var shortcutAction: ShortcutAction? {
        switch self {
        case .newConnection:
            return .newConnection
        case .deleteConnections, .deleteTeamConnections:
            return .delete
        default:
            return nil
        }
    }
}

internal typealias WelcomeMenuItem = SidebarMenuItem<WelcomeMenuCommand>
internal typealias WelcomeMenuSection = SidebarMenuSection<WelcomeMenuCommand>

internal struct WelcomeMenuContext {
    internal let rows: [LibraryRowID]
    internal let resolved: WelcomeResolvedRows
    internal let connections: [UUID: DatabaseConnection]
    internal let groups: [ConnectionGroup]
    internal let linkedFolderConnectionIds: Set<UUID>
    internal let disconnectableConnectionIds: Set<UUID>
    internal let reconnectableConnectionIds: Set<UUID>
    // Off hides Include and Exclude: a connection's Local only state only matters to a provider that syncs it.
    internal let syncProvider: SyncProviderSetting
    internal let isCompareSyncEnabled: Bool
    internal let canPublishToTeamCatalog: Bool
    internal let teamLibraryTeams: [TeamLibraryTeam]
    internal let hasTeamLibraryConflicts: Bool
    internal var projects: [ConnectionProject] = []
    // Team Library rows of teams whose library this account writes, by the role the core reports.
    internal var editableTeamConnectionIds: Set<UUID> = []
    // Those in a vault whose server keeps earlier versions.
    internal var historyConnectionIds: Set<UUID> = []
    internal var vaults: [TeamLibraryVault] = []
    internal var canMakeVault = false
}

@MainActor
internal enum WelcomeMenuSpec {
    internal static func sections(for context: WelcomeMenuContext) -> [WelcomeMenuSection] {
        let resolved = context.resolved
        guard !context.rows.isEmpty else { return backgroundSections(context) }

        let onlyHeaders = context.rows.allSatisfy { row in
            if case .section = row { return true }
            return false
        }
        if onlyHeaders {
            if case .section(.vault(let id))? = context.rows.first, context.rows.count == 1 {
                return vaultSections(id, context: context)
            }
            guard context.rows == [.section(.recent)] else { return backgroundSections(context) }
            return [WelcomeMenuSection([.command(Titles.clearRecent, .clearRecent)])]
        }

        if !resolved.groupIds.isEmpty, resolved.savedConnectionIds.isEmpty, resolved.sharedConnectionIds.isEmpty {
            guard resolved.groupIds.count == 1, let groupId = resolved.groupIds.first else {
                return moveToProjectSubmenu(connectionIds: [], groupIds: resolved.groupIds, context: context)
                    .map { [WelcomeMenuSection([$0])] } ?? []
            }
            return groupSections(groupId, context: context)
        }

        if resolved.savedConnectionIds.isEmpty {
            guard !resolved.sharedConnectionIds.isEmpty else { return backgroundSections(context) }
            return sharedSections(context)
        }

        guard resolved.sharedConnectionIds.isEmpty, resolved.groupIds.isEmpty else {
            let count = resolved.savedConnectionIds.count + resolved.sharedConnectionIds.count
            var sections = [WelcomeMenuSection([.command(Titles.connect(count: count), .connect(context.rows))])]
            if resolved.sharedConnectionIds.isEmpty,
               let move = moveToProjectSubmenu(
                   connectionIds: resolved.savedConnectionIds,
                   groupIds: resolved.groupIds,
                   context: context
               ) {
                sections.append(WelcomeMenuSection([move]))
            }
            return sections
        }

        if resolved.savedConnectionIds.count == 1,
           let id = resolved.savedConnectionIds.first,
           let connection = context.connections[id] {
            return singleConnectionSections(connection, section: section(of: id, in: context.rows), context: context)
        }
        return multipleConnectionSections(context)
    }

    // The toolbar's Actions menu. Clear Recent belongs to the Recent header, which refuses selection.
    internal static func actionSections(for context: WelcomeMenuContext, showsRecent: Bool) -> [WelcomeMenuSection] {
        sections(for: context) + (showsRecent ? [WelcomeMenuSection([.command(Titles.clearRecent, .clearRecent)])] : [])
    }

    // MARK: - Background

    private static func vaultSections(_ id: String, context: WelcomeMenuContext) -> [WelcomeMenuSection] {
        var items: [WelcomeMenuItem] = [.command(Titles.vaultSettings, .vaultSettings(id))]
        if context.canMakeVault {
            items.append(.command(Titles.newVault, .newVault(teamID: context.vaults.first { $0.id == id }?.teamID)))
        }
        return [WelcomeMenuSection(items)]
    }

    private static func backgroundSections(_ context: WelcomeMenuContext) -> [WelcomeMenuSection] {
        var new: [WelcomeMenuItem] = [
            .command(Titles.newConnection, .newConnection),
            .command(Titles.newGroup, .newGroup),
        ]
        if context.canMakeVault {
            new.append(.command(Titles.newVault, .newVault(teamID: nil)))
        }
        return [
            WelcomeMenuSection(new),
            WelcomeMenuSection([
                .submenu(title: Titles.importTitle, sections: ImportCommand.groups.map { group in
                    WelcomeMenuSection(group.map { WelcomeMenuItem.command($0.title, menuCommand(for: $0)) })
                }),
            ]),
        ]
    }

    internal static func menuCommand(for command: ImportCommand) -> WelcomeMenuCommand {
        switch command {
        case .connectionsFile: .importConnections
        case .url: .importFromURL
        case .otherApp: .importFromApp
        case .aws: .importFromAWS
        case .projectFolder: .openProjectFolder
        }
    }

    // MARK: - Connections

    private static func singleConnectionSections(
        _ connection: DatabaseConnection,
        section: LibrarySectionKind,
        context: WelcomeMenuContext
    ) -> [WelcomeMenuSection] {
        let id = connection.id
        let connectTitle = context.reconnectableConnectionIds.contains(id) ? Titles.reconnect : Titles.connect(count: 1)
        var primary: [WelcomeMenuItem] = [
            .command(connectTitle, .connect(context.rows)),
            .command(Titles.openWithAssistant, .openWithAssistant(id)),
        ]
        if context.disconnectableConnectionIds.contains(id) {
            primary.append(.command(Titles.disconnect, .disconnect(id)))
        }

        var manage: [WelcomeMenuItem] = [
            .command(Titles.edit, .edit(id)),
            .command(Titles.rename, .rename(.connection(id, section: section))),
            .command(Titles.duplicate, .duplicate(id)),
        ]
        if connection.isSample {
            manage.append(.command(Titles.resetSampleDatabase, .resetSampleDatabase))
        }
        if context.isCompareSyncEnabled {
            manage.append(.command(Titles.compareAndSync, .compareAndSync(id)))
        }

        let currentGroupId = validGroupId(of: connection, groups: context.groups)
        var organize: [WelcomeMenuItem] = [
            .command(
                connection.isFavorite ? Titles.removeFromFavorites : Titles.addToFavorites,
                .setFavorite([id], !connection.isFavorite)
            ),
        ]
        if section == .recent {
            organize.append(.command(Titles.removeFromRecent, .removeFromRecent([id])))
        }
        organize.append(shareSubmenu([id], context: context))
        organize.append(moveToGroupSubmenu([id], currentGroupId: currentGroupId, groups: context.groups))
        if currentGroupId != nil {
            organize.append(.command(Titles.removeFromGroup, .moveToGroup([id], nil)))
        }
        if let move = moveToProjectSubmenu(connectionIds: [id], groupIds: [], context: context) {
            organize.append(move)
        }
        if let item = syncItem([id], allLocalOnly: connection.localOnly, provider: context.syncProvider) {
            organize.append(item)
        }

        let deleteTitle = section == .connections ? Titles.delete(count: 1) : Titles.deleteConnection
        return [
            WelcomeMenuSection(primary),
            WelcomeMenuSection(manage),
            WelcomeMenuSection(organize),
            WelcomeMenuSection([.command(deleteTitle, .deleteConnections([id]))]),
        ]
    }

    private static func multipleConnectionSections(_ context: WelcomeMenuContext) -> [WelcomeMenuSection] {
        let ids = context.resolved.savedConnectionIds
        let connections = ids.compactMap { context.connections[$0] }
        let allFavorite = connections.allSatisfy(\.isFavorite)

        var organize: [WelcomeMenuItem] = [
            .command(allFavorite ? Titles.removeFromFavorites : Titles.addToFavorites, .setFavorite(ids, !allFavorite)),
        ]
        if context.resolved.sections == [.recent] {
            organize.append(.command(Titles.removeFromRecent, .removeFromRecent(ids)))
        }
        organize.append(shareSubmenu(ids, context: context))
        organize.append(moveToGroupSubmenu(ids, currentGroupId: nil, groups: context.groups))
        if connections.contains(where: { validGroupId(of: $0, groups: context.groups) != nil }) {
            organize.append(.command(Titles.removeFromGroup, .moveToGroup(ids, nil)))
        }
        if let move = moveToProjectSubmenu(connectionIds: ids, groupIds: [], context: context) {
            organize.append(move)
        }
        if let item = syncItem(ids, allLocalOnly: connections.allSatisfy(\.localOnly), provider: context.syncProvider) {
            organize.append(item)
        }

        return [
            WelcomeMenuSection([.command(Titles.connect(count: ids.count), .connect(context.rows))]),
            WelcomeMenuSection(organize),
            WelcomeMenuSection([.command(Titles.delete(count: ids.count), .deleteConnections(ids))]),
        ]
    }

    private static func sharedSections(_ context: WelcomeMenuContext) -> [WelcomeMenuSection] {
        let ids = context.resolved.sharedConnectionIds
        var sections = [WelcomeMenuSection([.command(Titles.connect(count: ids.count), .connect(context.rows))])]
        if ids.count == 1, let id = ids.first, context.linkedFolderConnectionIds.contains(id) {
            sections.append(WelcomeMenuSection([.command(Titles.showInFinder, .showInFinder(id))]))
        }
        if ids.count == 1, let id = ids.first {
            var manage: [WelcomeMenuItem] = []
            if context.editableTeamConnectionIds.contains(id) { manage.append(.command(Titles.edit, .editTeamConnection(id))) }
            if context.historyConnectionIds.contains(id) {
                manage.append(.command(Titles.showHistory, .showTeamConnectionHistory(id)))
            }
            if !manage.isEmpty { sections.append(WelcomeMenuSection(manage)) }
        }
        let inTeamLibrary = context.rows.contains { row in
            if case .connection(_, let section) = row { return section.isTeamLibrary }
            return false
        }
        if inTeamLibrary, context.hasTeamLibraryConflicts {
            sections.append(WelcomeMenuSection([.command(Titles.resolveTeamLibraryConflicts, .resolveTeamLibraryConflicts)]))
        }
        if WelcomeDeleteIntent.team(ids, editable: context.editableTeamConnectionIds) != nil {
            sections.append(WelcomeMenuSection([.command(Titles.delete(count: ids.count), .deleteTeamConnections(ids))]))
        }
        return sections
    }

    private static func shareSubmenu(_ ids: [UUID], context: WelcomeMenuContext) -> WelcomeMenuItem {
        var publish: [WelcomeMenuItem] = [.command(Titles.exportToFile(count: ids.count), .exportToFile(ids))]
        if context.canPublishToTeamCatalog {
            publish.append(.command(Titles.publishToTeamCatalog(count: ids.count), .publishToTeamCatalog(ids)))
        }
        if context.teamLibraryTeams.count == 1, let team = context.teamLibraryTeams.first {
            publish.append(.command(Titles.publishToTeamLibrary(count: ids.count), .publishToTeamLibrary(ids, teamID: team.id)))
        } else if context.teamLibraryTeams.count > 1 {
            publish.append(.submenu(
                title: Titles.publishToTeamLibrarySubmenu(count: ids.count),
                items: context.teamLibraryTeams.map { team in
                    .command(Titles.teamName(team.name), .publishToTeamLibrary(ids, teamID: team.id))
                }
            ))
        }
        guard ids.count == 1, let id = ids.first else {
            return .submenu(title: Titles.share, sections: [WelcomeMenuSection(publish)])
        }
        var copy: [WelcomeMenuItem] = [.command(Titles.copyTableProLink, .copyTableProLink(id))]
        if let connection = context.connections[id], ConnectionURLFormatter.canFormat(connection) {
            copy.insert(.command(Titles.copyConnectionString, .copyConnectionString(id)), at: 0)
        }
        return .submenu(title: Titles.share, sections: [WelcomeMenuSection(copy), WelcomeMenuSection(publish)])
    }

    private static func moveToGroupSubmenu(_ ids: [UUID], currentGroupId: UUID?, groups: [ConnectionGroup]) -> WelcomeMenuItem {
        let graph = LibraryGroupGraph(groups: groups)
        let groupsById = Dictionary(groups.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let entries: [WelcomeMenuItem] = graph.flattened().compactMap { flat in
            guard let group = groupsById[flat.id] else { return nil }
            return .command(SidebarMenuEntry(
                title: group.name,
                command: .moveToGroup(ids, group.id),
                isOn: currentGroupId == group.id,
                indentationLevel: flat.depth,
                symbol: groupSymbol(group)
            ))
        }
        return .submenu(title: Titles.moveToGroup, sections: [
            WelcomeMenuSection(entries),
            WelcomeMenuSection([.command(Titles.newGroup, .moveToNewGroup(ids))]),
        ])
    }

    private static func syncItem(_ ids: [UUID], allLocalOnly: Bool, provider: SyncProviderSetting) -> WelcomeMenuItem? {
        guard let title = allLocalOnly ? Titles.includeInSync(provider) : Titles.excludeFromSync(provider) else { return nil }
        return .command(title, .setIncludedInSync(ids, allLocalOnly))
    }

    // MARK: - Groups

    private static func groupSections(_ groupId: UUID, context: WelcomeMenuContext) -> [WelcomeMenuSection] {
        let graph = LibraryGroupGraph(groups: context.groups)
        guard let group = context.groups.first(where: { $0.id == groupId }) else { return [] }

        var edit: [WelcomeMenuItem] = [
            .command(Titles.editGroup, .editGroup(groupId)),
            .command(Titles.rename, .rename(.group(groupId))),
        ]
        if graph.canCreateSubgroup(under: groupId) {
            edit.append(.command(Titles.newSubgroup, .newSubgroup(groupId)))
        }

        let symbolName = LibraryGlyph.groupSymbol(group.iconName)
        var arrange: [WelcomeMenuItem] = [
            .submenu(title: Titles.color, items: ConnectionColor.allCases.map { color in
                .command(SidebarMenuEntry(
                    title: color.displayName,
                    command: .setGroupColor(groupId, color),
                    isOn: group.color == color,
                    symbol: SidebarMenuSymbol(systemName: symbolName, color: color)
                ))
            }),
        ]
        let moveTargets = moveTargetSections(for: groupId, graph: graph, groups: context.groups)
        if !moveTargets.isEmpty {
            arrange.append(.submenu(title: Titles.moveGroupTo, sections: moveTargets))
        }
        if let move = moveToProjectSubmenu(connectionIds: [], groupIds: [groupId], context: context) {
            arrange.append(move)
        }

        return [
            WelcomeMenuSection(edit),
            WelcomeMenuSection(arrange),
            WelcomeMenuSection([.command(Titles.deleteGroup, .deleteGroup(groupId))]),
        ]
    }

    private static func moveTargetSections(
        for groupId: UUID,
        graph: LibraryGroupGraph,
        groups: [ConnectionGroup]
    ) -> [WelcomeMenuSection] {
        let groupsById = Dictionary(groups.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let currentParent = graph.parentId(of: groupId)
        let targets: [WelcomeMenuItem] = graph.flattened().compactMap { flat in
            guard flat.id != groupId,
                  graph.canPlace(groupId, under: flat.id),
                  let target = groupsById[flat.id] else { return nil }
            return .command(SidebarMenuEntry(
                title: target.name,
                command: .moveGroup(groupId, flat.id),
                isOn: currentParent == flat.id,
                indentationLevel: flat.depth,
                symbol: groupSymbol(target)
            ))
        }
        guard !targets.isEmpty || currentParent != nil else { return [] }
        return [
            WelcomeMenuSection([
                .command(SidebarMenuEntry(
                    title: Titles.topLevel,
                    command: .moveGroup(groupId, nil),
                    isOn: currentParent == nil
                )),
            ]),
            WelcomeMenuSection(targets),
        ]
    }

    // MARK: - Projects

    // Offered on what carries a project of its own: an ungrouped connection and a top-level group. A
    // grouped connection and a subgroup follow their top-level group.
    private static func moveToProjectSubmenu(
        connectionIds: [UUID],
        groupIds: [UUID],
        context: WelcomeMenuContext
    ) -> WelcomeMenuItem? {
        guard !context.projects.isEmpty, !(connectionIds.isEmpty && groupIds.isEmpty) else { return nil }
        let connections = connectionIds.compactMap { context.connections[$0] }
        guard connections.count == connectionIds.count,
              connections.allSatisfy({ validGroupId(of: $0, groups: context.groups) == nil }) else { return nil }
        let graph = LibraryGroupGraph(groups: context.groups)
        let groups = groupIds.compactMap { id in context.groups.first { $0.id == id } }
        guard groups.count == groupIds.count,
              groups.allSatisfy({ graph.parentId(of: $0.id) == nil }) else { return nil }

        // An id no project holds reads as none.
        let known = Set(context.projects.map(\.id))
        let current = Set((connections.map(\.projectId) + groups.map(\.projectId)).map { id in
            id.flatMap { known.contains($0) ? $0 : nil }
        })
        let shared: UUID?? = current.count == 1 ? current.first : nil
        func entry(_ title: String, _ projectId: UUID?) -> WelcomeMenuItem {
            .command(SidebarMenuEntry(
                title: title,
                command: .moveToProject(connectionIds: connectionIds, groupIds: groupIds, projectId: projectId),
                isOn: shared == .some(projectId)
            ))
        }
        return .submenu(title: Titles.moveToProject, sections: [
            WelcomeMenuSection([entry(Titles.noProject, nil)]),
            WelcomeMenuSection(context.projects.map { entry($0.name, $0.id) }),
        ])
    }

    // MARK: - Helpers

    private static func groupSymbol(_ group: ConnectionGroup) -> SidebarMenuSymbol {
        SidebarMenuSymbol(systemName: LibraryGlyph.groupSymbol(group.iconName), color: group.color)
    }

    private static func section(of connectionId: UUID, in rows: [LibraryRowID]) -> LibrarySectionKind {
        for row in rows {
            if case .connection(let id, let section) = row, id == connectionId {
                return section
            }
        }
        return .connections
    }

    private static func validGroupId(of connection: DatabaseConnection, groups: [ConnectionGroup]) -> UUID? {
        guard let groupId = connection.groupId, groups.contains(where: { $0.id == groupId }) else { return nil }
        return groupId
    }
}

internal extension WelcomeMenuSpec {
    enum Titles {
        static var newConnection: String { String(localized: "New Connection…") }
        static var newGroup: String { String(localized: "New Group…") }
        static var newVault: String { String(localized: "New Vault…") }
        static var vaultSettings: String { String(localized: "Vault Settings…") }
        static var importTitle: String { String(localized: "Import") }
        static var disconnect: String { String(localized: "Disconnect") }
        static var reconnect: String { String(localized: "Reconnect") }
        static var edit: String { String(localized: "Edit…") }
        static var showHistory: String { String(localized: "Show History") }
        static var rename: String { String(localized: "Rename") }
        static var duplicate: String { String(localized: "Duplicate") }
        static var compareAndSync: String { String(localized: "Compare & Sync With…") }
        static var addToFavorites: String { String(localized: "Add to Favorites") }
        static var removeFromFavorites: String { String(localized: "Remove from Favorites") }
        static var removeFromRecent: String { String(localized: "Remove from Recent") }
        static var clearRecent: String { String(localized: "Clear Recent") }
        static var share: String { String(localized: "Share") }
        static var copyConnectionString: String { String(localized: "Copy Connection String") }
        static var copyTableProLink: String { String(localized: "Copy TablePro Link") }
        static var moveToGroup: String { String(localized: "Move to Group") }
        static var moveToProject: String { String(localized: "Move to Project") }
        static var noProject: String { String(localized: "None") }
        static var removeFromGroup: String { String(localized: "Remove from Group") }
        static func includeInSync(_ provider: SyncProviderSetting) -> String? {
            switch provider {
            case .off: nil
            case .iCloud: String(localized: "Include in iCloud Sync")
            case .tableproSync: String(localized: "Include in TablePro Sync")
            }
        }

        static func excludeFromSync(_ provider: SyncProviderSetting) -> String? {
            switch provider {
            case .off: nil
            case .iCloud: String(localized: "Exclude from iCloud Sync")
            case .tableproSync: String(localized: "Exclude from TablePro Sync")
            }
        }
        static var deleteConnection: String { String(localized: "Delete Connection…") }
        static var showInFinder: String { String(localized: "Show in Finder") }
        static var newSubgroup: String { String(localized: "New Subgroup…") }
        static var editGroup: String { String(localized: "Edit Group…") }
        static var color: String { String(localized: "Color") }
        static var moveGroupTo: String { String(localized: "Move Group To") }
        static var topLevel: String { String(localized: "Top Level") }
        static var deleteGroup: String { String(localized: "Delete Group…") }

        static let openWithAssistant = String(localized: "Open with Assistant")
        static var resetSampleDatabase: String { String(localized: "Reset Sample Database…") }

        static func connect(count: Int) -> String {
            count == 1
                ? String(localized: "Connect")
                : String(format: String(localized: "Connect %d Connections"), count)
        }

        static func exportToFile(count: Int) -> String {
            count == 1
                ? String(localized: "Export to File…")
                : String(format: String(localized: "Export %d Connections to File…"), count)
        }

        static func publishToTeamCatalog(count: Int) -> String {
            count == 1
                ? String(localized: "Publish to Team Catalog…")
                : String(format: String(localized: "Publish %d Connections to Team Catalog…"), count)
        }

        static func publishToTeamLibrary(count: Int) -> String {
            count == 1
                ? String(localized: "Publish to Team Library…")
                : String(format: String(localized: "Publish %d Connections to Team Library…"), count)
        }

        static func publishToTeamLibrarySubmenu(count: Int) -> String {
            count == 1
                ? String(localized: "Publish to Team Library")
                : String(format: String(localized: "Publish %d Connections to Team Library"), count)
        }

        static func teamName(_ name: String) -> String {
            String(format: String(localized: "%@…"), name)
        }

        static var resolveTeamLibraryConflicts: String { String(localized: "Resolve Team Library Conflicts…") }

        static func delete(count: Int) -> String {
            count == 1
                ? String(localized: "Delete…")
                : String(format: String(localized: "Delete %d Connections…"), count)
        }
    }
}
