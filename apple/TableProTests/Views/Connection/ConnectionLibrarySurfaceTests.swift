//
//  ConnectionLibrarySurfaceTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProImport
import TableProPluginKit
import Testing

@MainActor
struct ConnectionLibrarySurfaceTests {
    @Test("Export writes saved queries and their global ones only as the accessory asks")
    func exportAccessoryOptions() {
        let choices = ConnectionExportChoices(counts: SavedQueryCounts(connectionScoped: 2, global: 3), canEncrypt: true)

        #expect(choices.options.includesSavedQueries)
        #expect(!choices.options.includesGlobalSavedQueries)
        #expect(!choices.options.includesCredentials)

        choices.includeGlobalSavedQueries = true
        choices.encrypts = true
        #expect(choices.options.includesGlobalSavedQueries)
        #expect(choices.options.includesCredentials)

        choices.includeSavedQueries = false
        #expect(!choices.options.includesSavedQueries)
        #expect(!choices.options.includesGlobalSavedQueries)
    }

    @Test("Without the Pro feature an export never carries credentials, whatever the box says")
    func exportWithoutEncryption() {
        let choices = ConnectionExportChoices(counts: SavedQueryCounts(connectionScoped: 0, global: 0), canEncrypt: false)
        choices.encrypts = true

        #expect(!choices.options.includesCredentials)
        #expect(!choices.offersSavedQueries)
        #expect(!choices.options.includesSavedQueries)
    }

    @Test("Counts that could not be read leave saved queries in, so the exporter reports a failure")
    func exportWithUnreadCounts() {
        let choices = ConnectionExportChoices(counts: nil, canEncrypt: true)

        #expect(choices.options.includesSavedQueries)
    }

    @Test("The Dock menu offers the five most recent connections, then favorites not among them")
    func dockMenuEntries() {
        let now = Date()
        var connections = (0..<7).map { DatabaseConnection(name: "c\($0)", type: .postgresql) }
        connections[6].isFavorite = true
        connections[0].isFavorite = true
        var lastConnected: [UUID: Date] = [:]
        for (index, connection) in connections.prefix(6).enumerated() {
            lastConnected[connection.id] = now.addingTimeInterval(TimeInterval(-index))
        }

        let entries = DockMenuEntries(connections: connections, lastConnected: lastConnected)

        #expect(entries.recent.map(\.name) == ["c0", "c1", "c2", "c3", "c4"])
        #expect(entries.favorites.map(\.name) == ["c6"])
        #expect(entries.others.map(\.name) == ["c5"])
    }

    private struct Row: Identifiable {
        let id: Int
    }

    private func section(_ id: String, title: String? = nil, rows: Int) -> FieldDrivenListSection<Row> {
        FieldDrivenListSection(id: id, title: title, items: (0..<rows).map { Row(id: $0) })
    }

    // The numbers are what an inset NSTableView with these rows measures on macOS 27.
    @Test("A list's height is its rows, its titles and the space above every title but the first")
    func fieldDrivenListHeight() {
        #expect(FieldDrivenListSizing.contentHeight(of: [section("a", rows: 3)], rowHeight: 28) == 110)
        #expect(FieldDrivenListSizing.contentHeight(of: [section("a", title: "A", rows: 2)], rowHeight: 40) == 134)
        let grouped = [section("a", title: "A", rows: 1), section("empty", title: "E", rows: 0), section("b", title: "B", rows: 2)]
        #expect(FieldDrivenListSizing.contentHeight(of: grouped, rowHeight: 40) == 226)
        #expect(FieldDrivenListSizing.contentHeight(of: grouped, rowHeight: 28) == 190)
    }

    @Test("The database switcher is as tall as its rows, from two rows up to its cap")
    func switcherHeightFollowsRows() {
        let one = DatabaseSwitcherSizing.listHeight(for: [section("containers", rows: 1)])
        let four = DatabaseSwitcherSizing.listHeight(for: [section("containers", rows: 4)])
        let withSystem = DatabaseSwitcherSizing.listHeight(
            for: [section("containers", rows: 4), section("system", title: "System", rows: 1)]
        )
        let many = DatabaseSwitcherSizing.listHeight(for: [section("containers", rows: 200)])

        #expect(one == DatabaseSwitcherSizing.rowHeight * 2)
        #expect(four > one)
        #expect(withSystem > four + DatabaseSwitcherSizing.rowHeight * 2)
        #expect(many == DatabaseSwitcherSizing.maximumListHeight)
    }

    @Test("The connection switcher is as tall as its rows, up to its cap")
    func connectionSwitcherHeightFollowsRows() {
        let two = ConnectionSwitcherSizing.listHeight(
            for: [section("active", title: "Active", rows: 1), section("saved", title: "Saved", rows: 1)]
        )
        let three = ConnectionSwitcherSizing.listHeight(
            for: [section("active", title: "Active", rows: 1), section("saved", title: "Saved", rows: 2)]
        )
        let many = ConnectionSwitcherSizing.listHeight(for: [section("saved", title: "Saved", rows: 200)])

        #expect(three == two + ConnectionSwitcherSizing.rowHeight + FieldDrivenListSizing.rowSpacing)
        #expect(three < ConnectionSwitcherSizing.maximumListHeight)
        #expect(many == ConnectionSwitcherSizing.maximumListHeight)
    }

    @Test("Choose Tables is as tall as its tables and schemas, from two rows up to its cap")
    func tableListHeightFollowsRows() {
        let none = DatabaseSearchTableListSizing.listHeight(rows: 0, schemas: 0)
        let two = DatabaseSearchTableListSizing.listHeight(rows: 2, schemas: 0)
        let six = DatabaseSearchTableListSizing.listHeight(rows: 6, schemas: 0)
        let grouped = DatabaseSearchTableListSizing.listHeight(rows: 6, schemas: 2)
        let many = DatabaseSearchTableListSizing.listHeight(rows: 500, schemas: 1)

        #expect(none == two)
        #expect(two < six)
        #expect(six < grouped)
        #expect(grouped < DatabaseSearchTableListSizing.maximumListHeight)
        #expect(many == DatabaseSearchTableListSizing.maximumListHeight)
    }

    @Test("Only a path on this Mac gets a path control; a URL or an in-memory name stays text")
    func pathControlTakesLocalPaths() {
        #expect(PathControl.url(for: "/tmp/shop.sqlite")?.path == "/tmp/shop.sqlite")
        #expect(PathControl.url(for: "~/shop.duckdb")?.path == NSString(string: "~/shop.duckdb").expandingTildeInPath)
        #expect(PathControl.url(for: ":memory:") == nil)
        #expect(PathControl.url(for: "md:analytics") == nil)
        #expect(PathControl.url(for: "  ") == nil)
    }

    @Test("A path control takes a folder only where the path it shows may be one")
    func pathControlTakesWhatItsPathMayBe() {
        #expect(PathControl.Accepted.files.takes(isDirectory: false))
        #expect(!PathControl.Accepted.files.takes(isDirectory: true))
        #expect(PathControl.Accepted.folders.takes(isDirectory: true))
        #expect(!PathControl.Accepted.folders.takes(isDirectory: false))
        #expect(PathControl.Accepted.filesAndFolders.takes(isDirectory: true))
        #expect(PathControl.Accepted.filesAndFolders.takes(isDirectory: false))
    }

    @Test("Regions chosen when the step opened lead the list, the rest keep their order")
    func chosenRegionsLead() {
        let regions = ["us-east-1", "eu-west-1", "ap-southeast-2"].compactMap { AWSRegionCatalog.regionOrCustom(id: $0) }

        let ordered = AWSDiscoveryConfigurationStep.leadingFirst(regions, leading: ["ap-southeast-2"])

        #expect(ordered.map(\.id) == ["ap-southeast-2", "us-east-1", "eu-west-1"])
    }

    @Test("A tag's menu holds Finder's commands, and a preset tag offers only Remove and Color")
    func tagTokenMenu() {
        let custom = ConnectionTag(name: "staging", isPreset: false, color: .orange)
        let preset = ConnectionTag(name: "production", isPreset: true, color: .red)

        let customTitles = TagTokenMenu.make(for: custom) { _ in }.items.map(\.title)
        let presetTitles = TagTokenMenu.make(for: preset) { _ in }.items.map(\.title)

        #expect(customTitles == [
            String(format: String(localized: "Remove Tag “%@”"), "staging"),
            String(localized: "Color"),
            String(localized: "Rename Tag…"),
            "",
            String(format: String(localized: "Delete Tag “%@”…"), "staging"),
        ])
        #expect(presetTitles == [String(format: String(localized: "Remove Tag “%@”"), "production"), String(localized: "Color")])
    }

    @Test("A tag's Color submenu checks its own color and runs the command for the one picked")
    func tagColorSubmenu() throws {
        let tag = ConnectionTag(name: "staging", isPreset: false, color: .orange)
        var received: TagTokenCommand?
        let menu = TagTokenMenu.make(for: tag) { received = $0 }
        let colors = try #require(menu.items.first { $0.title == String(localized: "Color") }?.submenu)

        #expect(colors.items.filter { $0.state == .on }.map(\.title) == [ConnectionColor.orange.displayName])
        let blue = try #require(colors.items.first { $0.title == ConnectionColor.blue.displayName })
        _ = (blue.target as? NSObject)?.perform(blue.action, with: blue)
        #expect(received == .setColor("staging", .blue))
    }
}
