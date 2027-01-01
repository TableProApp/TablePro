//
//  WelcomeMenuSpecTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProConnectionLibrary
import Testing

@MainActor
struct WelcomeMenuSpecTests {
    func context(
        rows: [LibraryRowID],
        connections: [DatabaseConnection] = [],
        groups: [ConnectionGroup] = [],
        disconnectable: Set<UUID> = [],
        reconnectable: Set<UUID> = [],
        linkedFolders: Set<UUID> = [],
        syncProvider: SyncProviderSetting = .off,
        isCompareSyncEnabled: Bool = false,
        teamLibraryTeams: [TeamLibraryTeam] = [],
        hasTeamLibraryConflicts: Bool = false,
        editableTeamConnections: Set<UUID> = [],
        historyConnections: Set<UUID> = []
    ) -> WelcomeMenuContext {
        var resolved = WelcomeResolvedRows()
        let byId = Dictionary(uniqueKeysWithValues: connections.map { ($0.id, $0) })
        for row in rows {
            switch row {
            case .section:
                resolved.hasSectionHeader = true
            case .group(let id):
                resolved.sections.insert(.connections)
                resolved.groupIds.append(id)
            case .connection(let id, let section):
                resolved.sections.insert(section)
                if section.acceptsSavedConnections, byId[id] != nil {
                    resolved.savedConnectionIds.append(id)
                } else if !section.acceptsSavedConnections {
                    resolved.sharedConnectionIds.append(id)
                }
            }
        }
        return WelcomeMenuContext(
            rows: rows,
            resolved: resolved,
            connections: byId,
            groups: groups,
            linkedFolderConnectionIds: linkedFolders,
            disconnectableConnectionIds: disconnectable,
            reconnectableConnectionIds: reconnectable,
            syncProvider: syncProvider,
            isCompareSyncEnabled: isCompareSyncEnabled,
            canPublishToTeamCatalog: false,
            teamLibraryTeams: teamLibraryTeams,
            hasTeamLibraryConflicts: hasTeamLibraryConflicts,
            editableTeamConnectionIds: editableTeamConnections,
            historyConnectionIds: historyConnections
        )
    }

    private func titles(_ sections: [WelcomeMenuSection]) -> [[String]] {
        sections.map { section in section.items.map(title(of:)) }
    }

    private func title(of item: WelcomeMenuItem) -> String {
        switch item {
        case .command(let entry):
            return entry.title
        case .submenu(let title, _):
            return title
        }
    }

    private func entries(_ sections: [WelcomeMenuSection]) -> [SidebarMenuEntry<WelcomeMenuCommand>] {
        sections.flatMap(\.items).compactMap { item in
            guard case .command(let entry) = item else { return nil }
            return entry
        }
    }

    private func submenu(_ title: String, in sections: [WelcomeMenuSection]) -> [WelcomeMenuSection]? {
        for section in sections {
            for item in section.items {
                if case .submenu(let itemTitle, let children) = item, itemTitle == title {
                    return children
                }
            }
        }
        return nil
    }

    @Test("Empty space offers creating and importing")
    func background() {
        let sections = WelcomeMenuSpec.sections(for: context(rows: []))
        #expect(titles(sections) == [["New Connection…", "New Group…"], ["Import"]])
    }

    @Test("The toolbar's Actions menu adds Clear Recent, which only the Recent header offers, while Recent is listed")
    func actionsAddClearRecent() {
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        let selected = context(rows: [.connection(connection.id, section: .connections)], connections: [connection])
        let row = WelcomeMenuSpec.sections(for: selected)

        #expect(titles(WelcomeMenuSpec.actionSections(for: selected, showsRecent: false)) == titles(row))
        #expect(titles(WelcomeMenuSpec.actionSections(for: selected, showsRecent: true)) == titles(row) + [["Clear Recent"]])
    }

    @Test("The Import submenu lists the shared import commands, grouped as the File menu groups them")
    func importSubmenuFollowsTheSharedList() throws {
        let sections = WelcomeMenuSpec.sections(for: context(rows: []))
        let children = try #require(submenu("Import", in: sections))
        let expectedTitles = ImportCommand.groups.map { group in group.map { $0.title } }
        let expectedCommands = ImportCommand.groups.flatMap { group in group.map { WelcomeMenuSpec.menuCommand(for: $0) } }

        #expect(titles(children) == expectedTitles)
        #expect(entries(children).map { $0.command } == expectedCommands)
        #expect(expectedCommands == [.importConnections, .importFromURL, .importFromApp, .importFromAWS, .openProjectFolder])
    }

    @Test("A single connection in the tree offers the full set, with Delete last on its own")
    func singleConnection() {
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(connection.id, section: .connections)],
            connections: [connection]
        ))
        let all = titles(sections)

        #expect(all.first == ["Connect", "Open with Assistant"])
        #expect(all.last == ["Delete…"])
        #expect(all.flatMap { $0 }.contains("Rename"))
        #expect(all.flatMap { $0 }.contains("Move to Group"))
        #expect(!all.flatMap { $0 }.contains("Remove from Group"))
        #expect(!all.flatMap { $0 }.contains("Disconnect"))
        #expect(!all.flatMap { $0 }.contains("Exclude from iCloud Sync"))
    }

    @Test("Share offers Copy Connection String only for a database with a URL TablePro can import")
    func copyConnectionStringNeedsAURLScheme() throws {
        func shareTitles(_ type: DatabaseType) throws -> [String] {
            let connection = DatabaseConnection(name: "Prod", type: type)
            let sections = WelcomeMenuSpec.sections(for: context(
                rows: [.connection(connection.id, section: .connections)],
                connections: [connection]
            ))
            return titles(try #require(submenu("Share", in: sections))).flatMap { $0 }
        }

        #expect(try shareTitles(.mysql).prefix(2) == ["Copy Connection String", "Copy TablePro Link"])
        for type in [DatabaseType.dynamodb, .databend] {
            let titles = try shareTitles(type)
            #expect(!titles.contains("Copy Connection String"), "\(type.rawValue)")
            #expect(titles.first == "Copy TablePro Link", "\(type.rawValue)")
        }
    }

    @Test("Only the sample connection offers Reset Sample Database, with the commands that manage it")
    func sampleConnectionResets() {
        let sample = DatabaseConnection(name: "Chinook (Sample)", type: .sqlite, isSample: true)
        let other = DatabaseConnection(name: "Prod", type: .mysql)
        let sampleSections = titles(WelcomeMenuSpec.sections(for: context(
            rows: [.connection(sample.id, section: .connections)],
            connections: [sample]
        )))
        let otherSections = titles(WelcomeMenuSpec.sections(for: context(
            rows: [.connection(other.id, section: .connections)],
            connections: [other]
        )))

        #expect(sampleSections[1].last == "Reset Sample Database…")
        #expect(!otherSections.flatMap { $0 }.contains("Reset Sample Database…"))
    }

    @Test("A lost connection offers Reconnect where Connect would be")
    func lostConnectionReconnects() {
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(connection.id, section: .connections)],
            connections: [connection],
            disconnectable: [connection.id],
            reconnectable: [connection.id]
        ))
        let first = titles(sections).first ?? []

        #expect(first.first == "Reconnect")
        #expect(!first.contains("Connect"))
        #expect(first.contains("Disconnect"))
    }

    @Test("Disconnect and iCloud appear only when they apply")
    func conditionalItems() {
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(connection.id, section: .connections)],
            connections: [connection],
            disconnectable: [connection.id],
            syncProvider: .iCloud
        ))
        let all = titles(sections).flatMap { $0 }

        #expect(all.contains("Disconnect"))
        #expect(all.contains("Exclude from iCloud Sync"))
    }

    @Test("Include and Exclude name the provider that syncs the connections")
    func syncItemNamesTheProvider() {
        let synced = DatabaseConnection(name: "Prod", type: .mysql)
        var local = DatabaseConnection(name: "Scratch", type: .mysql)
        local.localOnly = true
        let item = { (connection: DatabaseConnection, provider: SyncProviderSetting) in
            self.titles(WelcomeMenuSpec.sections(for: self.context(
                rows: [.connection(connection.id, section: .connections)],
                connections: [connection],
                syncProvider: provider
            ))).flatMap { $0 }.filter { $0.contains("Sync") }
        }

        #expect(item(synced, .tableproSync) == ["Exclude from TablePro Sync"])
        #expect(item(local, .tableproSync) == ["Include in TablePro Sync"])
        #expect(item(local, .iCloud) == ["Include in iCloud Sync"])
        #expect(item(synced, .off).isEmpty)
    }

    @Test("A Favorites row names what Delete removes and offers removing the favorite")
    func favoritesRow() {
        var connection = DatabaseConnection(name: "Prod", type: .mysql)
        connection.isFavorite = true
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(connection.id, section: .favorites)],
            connections: [connection]
        ))
        let all = titles(sections)

        #expect(all.flatMap { $0 }.contains("Remove from Favorites"))
        #expect(all.last == ["Delete Connection…"])
    }

    @Test("A Recent row can be removed from Recent, and the header clears it")
    func recentRowAndHeader() {
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        let row = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(connection.id, section: .recent)],
            connections: [connection]
        ))
        let header = WelcomeMenuSpec.sections(for: context(rows: [.section(.recent)]))

        #expect(titles(row).flatMap { $0 }.contains("Remove from Recent"))
        #expect(titles(header) == [["Clear Recent"]])
    }

    @Test("Move to Group checks the group a connection is in and indents nested groups")
    func moveToGroupMarksCurrent() throws {
        let parent = ConnectionGroup(name: "Acme")
        let child = ConnectionGroup(name: "Europe", parentId: parent.id)
        var connection = DatabaseConnection(name: "Prod", type: .mysql)
        connection.groupId = child.id
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(connection.id, section: .connections)],
            connections: [connection],
            groups: [parent, child]
        ))

        let move = try #require(submenu("Move to Group", in: sections))
        let entries = move[0].items.compactMap { item -> SidebarMenuEntry<WelcomeMenuCommand>? in
            guard case .command(let entry) = item else { return nil }
            return entry
        }
        #expect(entries.map(\.title) == ["Acme", "Europe"])
        #expect(entries.map(\.indentationLevel) == [0, 1])
        #expect(entries.map(\.isOn) == [false, true])
        #expect(titles(sections).flatMap { $0 }.contains("Remove from Group"))
    }

    @Test("A group at the nesting cap offers no New Subgroup")
    func groupAtCap() {
        let one = ConnectionGroup(name: "1")
        let two = ConnectionGroup(name: "2", parentId: one.id)
        let three = ConnectionGroup(name: "3", parentId: two.id)
        let groups = [one, two, three]

        let atCap = WelcomeMenuSpec.sections(for: context(rows: [.group(three.id)], groups: groups))
        let belowCap = WelcomeMenuSpec.sections(for: context(rows: [.group(one.id)], groups: groups))

        #expect(!titles(atCap).flatMap { $0 }.contains("New Subgroup…"))
        #expect(titles(belowCap).flatMap { $0 }.contains("New Subgroup…"))
        #expect(titles(atCap).last == ["Delete Group…"])
    }

    @Test("A group offers Edit Group… beside Rename")
    func groupOffersEdit() throws {
        let group = ConnectionGroup(name: "Acme")
        let sections = WelcomeMenuSpec.sections(for: context(rows: [.group(group.id)], groups: [group]))

        #expect(titles(sections).first == ["Edit Group…", "Rename", "New Subgroup…"])
        let edit = try #require(entries(sections).first { $0.title == "Edit Group…" })
        #expect(edit.command == .editGroup(group.id))
    }

    @Test("Move to Group draws each group's own symbol in its own colour")
    func moveToGroupDrawsEachGroupsSymbol() throws {
        let servers = ConnectionGroup(name: "Servers", color: .blue, iconName: "server.rack")
        let plain = ConnectionGroup(name: "Acme", color: .red)
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(connection.id, section: .connections)],
            connections: [connection],
            groups: [servers, plain]
        ))

        let move = try #require(submenu("Move to Group", in: sections))
        let symbols = Dictionary(uniqueKeysWithValues: entries([move[0]]).compactMap { entry in
            entry.symbol.map { (entry.title, $0) }
        })
        #expect(symbols["Servers"] == SidebarMenuSymbol(systemName: LibraryGlyph.groupSymbol("server.rack"), color: .blue))
        #expect(symbols["Acme"] == SidebarMenuSymbol(systemName: "folder.fill", color: .red))
    }

    @Test("Move Group To draws each target's own symbol")
    func moveGroupToDrawsTargetSymbols() throws {
        let moving = ConnectionGroup(name: "Moving")
        let target = ConnectionGroup(name: "Servers", color: .green, iconName: "server.rack")
        let sections = WelcomeMenuSpec.sections(for: context(rows: [.group(moving.id)], groups: [moving, target]))

        let move = try #require(submenu("Move Group To", in: sections))
        let symbols = entries(Array(move.dropFirst())).map(\.symbol)
        #expect(symbols == [SidebarMenuSymbol(systemName: LibraryGlyph.groupSymbol("server.rack"), color: .green)])
    }

    @Test("The Color submenu previews every colour on the group's own symbol")
    func colorSubmenuPreviewsGroupSymbol() throws {
        let group = ConnectionGroup(name: "Servers", color: .blue, iconName: "server.rack")
        let sections = WelcomeMenuSpec.sections(for: context(rows: [.group(group.id)], groups: [group]))

        let colors = try #require(submenu("Color", in: sections))
        let symbols = entries(colors).compactMap(\.symbol)
        #expect(symbols.count == ConnectionColor.allCases.count)
        #expect(symbols.map(\.systemName).allSatisfy { $0 == LibraryGlyph.groupSymbol("server.rack") })
        #expect(symbols.map(\.color) == ConnectionColor.allCases)
        #expect(entries(colors).filter { $0.isOn == true }.map(\.title) == [ConnectionColor.blue.displayName])
    }

    @Test("Several connections share one menu with counted titles")
    func multipleConnections() {
        let first = DatabaseConnection(name: "A", type: .mysql)
        let second = DatabaseConnection(name: "B", type: .mysql)
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [
                .connection(first.id, section: .connections),
                .connection(second.id, section: .connections),
            ],
            connections: [first, second]
        ))
        let all = titles(sections)

        #expect(all.first == ["Connect 2 Connections"])
        #expect(all.last == ["Delete 2 Connections…"])
    }

    @Test("A linked folder connection can be shown in Finder and nothing else is offered")
    func linkedConnection() {
        let id = UUID()
        let sections = WelcomeMenuSpec.sections(for: context(
            rows: [.connection(id, section: .linkedFolders)],
            linkedFolders: [id]
        ))

        #expect(titles(sections) == [["Connect"], ["Show in Finder"]])
    }

    @Test("A Team Library connection offers Resolve Team Library Conflicts only while one is open")
    func teamLibraryConflicts() {
        let row = LibraryRowID.connection(UUID(), section: .teamLibrary)

        #expect(titles(WelcomeMenuSpec.sections(for: context(rows: [row]))) == [["Connect"]])
        #expect(titles(WelcomeMenuSpec.sections(for: context(rows: [row], hasTeamLibraryConflicts: true))) == [
            ["Connect"], ["Resolve Team Library Conflicts…"]
        ])
    }

    @Test("A team connection shows its history where its vault keeps one, one connection at a time")
    func teamLibraryHistory() {
        let ids = [UUID(), UUID()]
        let rows = ids.map { LibraryRowID.connection($0, section: .teamLibrary) }

        let one = WelcomeMenuSpec.sections(for: context(rows: [rows[0]], historyConnections: Set(ids)))
        let two = WelcomeMenuSpec.sections(for: context(rows: rows, historyConnections: Set(ids)))

        #expect(titles(one) == [["Connect"], ["Show History"]])
        #expect(entries(one).map(\.command).contains(.showTeamConnectionHistory(ids[0])))
        #expect(!titles(two).joined().contains("Show History"))
    }

    @Test("A Team Library connection offers Edit to an owner, admin or editor of its team, and never to a member")
    func teamLibraryEdit() {
        let id = UUID()
        let row = LibraryRowID.connection(id, section: .teamLibrary)

        let editor = WelcomeMenuSpec.sections(for: context(rows: [row], editableTeamConnections: [id]))
        #expect(titles(editor) == [["Connect"], ["Edit…"], ["Delete…"]])
        #expect(entries(editor).map(\.command).contains(.editTeamConnection(id)))
        #expect(titles(WelcomeMenuSpec.sections(for: context(rows: [row]))) == [["Connect"]])
        let two = WelcomeMenuSpec.sections(for: context(
            rows: [row, .connection(UUID(), section: .teamLibrary)],
            editableTeamConnections: [id]
        ))
        #expect(!titles(two).joined().contains("Edit…"))
    }

    @Test("Team Library connections are deleted together only when this account writes the library of each")
    func teamLibraryDelete() {
        let ids = [UUID(), UUID()]
        let rows = ids.map { LibraryRowID.connection($0, section: .teamLibrary) }

        let both = WelcomeMenuSpec.sections(for: context(rows: rows, editableTeamConnections: Set(ids)))
        #expect(titles(both) == [["Connect 2 Connections"], ["Delete 2 Connections…"]])
        #expect(entries(both).last?.command == .deleteTeamConnections(ids))
        #expect(WelcomeMenuCommand.deleteTeamConnections(ids).shortcutAction == .delete)

        let one = WelcomeMenuSpec.sections(for: context(rows: rows, editableTeamConnections: [ids[0]]))
        #expect(titles(one) == [["Connect 2 Connections"]])
    }

    @Test("The Delete key takes Team Library rows only when this account writes the library of each")
    func teamLibraryDeleteIntent() {
        let ids = [UUID(), UUID()]

        #expect(WelcomeDeleteIntent.team(ids, editable: Set(ids)) == .teamConnections(ids))
        #expect(WelcomeDeleteIntent.team(ids, editable: [ids[0]]) == nil)
        #expect(WelcomeDeleteIntent.team([], editable: Set(ids)) == nil)
    }

    @Test("Publish to Team Library names the one team, or lists each team this account writes to")
    func publishNamesTheTeam() {
        let connection = DatabaseConnection(name: "Prod")
        let acme = TeamLibraryTeam(id: "team_acme", name: "Acme")
        let globex = TeamLibraryTeam(id: "team_globex", name: "Globex")
        func publishItems(_ teams: [TeamLibraryTeam]) -> [WelcomeMenuItem] {
            let sections = WelcomeMenuSpec.sections(for: context(
                rows: [.connection(connection.id, section: .connections)],
                connections: [connection],
                teamLibraryTeams: teams
            ))
            return sections.flatMap(\.items).flatMap { item -> [WelcomeMenuItem] in
                guard case .submenu(let title, let nested) = item, title == "Share" else { return [] }
                return nested.flatMap(\.items).filter { self.title(of: $0).hasPrefix("Publish to Team Library") }
            }
        }

        let one = publishItems([acme])
        #expect(one.map { title(of: $0) } == ["Publish to Team Library…"])
        guard case .command(let entry) = one.first else {
            Issue.record("Expected a command, got \(one)")
            return
        }
        #expect(entry.command == .publishToTeamLibrary([connection.id], teamID: "team_acme"))

        let two = publishItems([acme, globex])
        guard case .submenu(_, let nested) = two.first else {
            Issue.record("Expected a submenu, got \(two)")
            return
        }
        #expect(nested.flatMap(\.items).map { title(of: $0) } == ["Acme…", "Globex…"])
        #expect(publishItems([]).isEmpty)
    }
}
