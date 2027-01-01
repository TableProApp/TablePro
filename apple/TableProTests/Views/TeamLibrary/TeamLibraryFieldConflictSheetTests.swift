//
//  TeamLibraryFieldConflictSheetTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import TableProFFI
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct TeamLibraryFieldConflictSheetTests {
    private typealias Presentation = TeamLibraryFieldConflictPresentation

    @Test("The known fields of each kind are the ones the core's schema has, since a restore keeps every other field", arguments: [
        ("library_connection", "LIBRARY_CONNECTION"), ("library_query", "LIBRARY_QUERY"), ("library_folder", "LIBRARY_FOLDER")
    ])
    func knownFieldsAreTheCores(kind: String, constant: String) throws {
        var root = URL(fileURLWithPath: #filePath)
        while root.lastPathComponent != "apple", root.path != "/" {
            root = root.deletingLastPathComponent()
        }
        let file = root.deletingLastPathComponent().appendingPathComponent("core/crates/records/src/schema/team.rs")
        let schema = try String(contentsOf: file, encoding: .utf8)
        let start = try #require(schema.range(of: "pub const \(constant): &[Field] = &["))
        let end = try #require(schema.range(of: "\n];", range: start.upperBound..<schema.endIndex))
        let fields = schema[start.upperBound..<end.lowerBound]
            .matches(of: /(?:field|placed)\(\s*"([^"]+)"/)
            .map { String($0.output.1) }

        #expect(fields.count >= 3)
        #expect(Presentation.knownOrder(of: kind).sorted() == fields.sorted())
    }

    @Test("Only the fields both sides changed show, in the editor's order, with the SQL as code")
    func queryConflictShowsTheContestedFields() {
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                fields: ["keyword", "name", "query"],
                mine: ["name": "Orders", "keyword": "ord", "query": "select mine", "sort_order": 1],
                theirs: ["name": "Open Orders", "keyword": "", "query": "select theirs", "sort_order": 1]
            ),
            teamName: "Acme"
        )

        #expect(presentation.shape == .bothChanged)
        #expect(presentation.title.contains("Orders"))
        #expect(presentation.message.contains("Acme"))
        #expect(presentation.rows == [
            Presentation.Row(field: "name", label: String(localized: "Name"), mine: .text("Orders"), theirs: .text("Open Orders")),
            Presentation.Row(field: "keyword", label: String(localized: "Keyword"), mine: .text("ord"), theirs: .empty),
            Presentation.Row(field: "query", label: "SQL", mine: .code("select mine"), theirs: .code("select theirs"))
        ])
    }

    @Test("A personal record both sides changed while this Mac's sync was off names this Mac and its other devices, never a team")
    func personalConflictNamesNoTeam() {
        let both = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c1",
                kind: "connection",
                scope: "personal",
                fields: ["name"],
                mine: ["name": "Prod (mine)"],
                theirs: ["name": "Prod (theirs)"]
            ),
            teamName: nil
        )
        let deletedElsewhere = Presentation(
            conflict: TeamConflictFixture.conflict("c2", kind: "connection", scope: "personal", theirs: nil),
            teamName: nil
        )
        let team = Presentation(conflict: TeamConflictFixture.conflict(), teamName: "Acme")

        #expect(both.personal)
        #expect(both.shape == .bothChanged)
        #expect(both.message.contains(String(localized: "other devices")))
        #expect(!both.message.contains(String(localized: "your team")))
        #expect(deletedElsewhere.shape == .teamDeleted)
        #expect(deletedElsewhere.title.contains(String(localized: "other devices")))
        #expect(!team.personal)
        #expect(team.message.contains("Acme"))
    }

    @Test("Numbers, switches, nested settings, missing values and a field a newer build wrote each read plainly")
    func connectionValuesReadPlainly() {
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c1",
                kind: "library_connection",
                fields: ["database", "localOnly", "port", "sshConfig", "zoneHint"],
                mine: [
                    "name": "Prod", "port": 5_432, "database": "", "localOnly": true,
                    "sshConfig": ["port": 22, "host": "bastion"], "zoneHint": "eu"
                ],
                theirs: ["name": "Prod", "port": 5_433, "database": "prod", "sshConfig": NSNull()]
            ),
            teamName: "Acme"
        )

        let fields = presentation.rows.map { $0.field }
        let labels = presentation.rows.map { $0.label }
        let mine = presentation.rows.map { $0.mine }
        let theirs = presentation.rows.map { $0.theirs }
        #expect(fields == ["port", "database", "sshConfig", "localOnly", "zoneHint"])
        #expect(labels == [
            String(localized: "Port"), String(localized: "Database"), String(localized: "SSH"),
            String(localized: "Local Only"), "zoneHint"
        ])
        #expect(mine == [
            .text("5432"), .empty, .code(#"{"host":"bastion","port":22}"#), .text(String(localized: "Yes")), .text("eu")
        ])
        #expect(theirs == [.text("5433"), .text("prod"), .notSet, .notSet, .notSet])
    }

    @Test("A team connection's server, database and SSH hosts show no userinfo, query or fragment")
    func destinationsWithoutSecrets() {
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c1",
                kind: "library_connection",
                fields: ["host", "database", "sshConfig"],
                mine: [
                    "name": "Prod", "host": "db.example.com", "database": "orders",
                    "sshConfig": ["host": "bastion.example.com", "port": 22, "jumpHosts": [["host": "hop.example.com", "port": 22]]]
                ],
                theirs: [
                    "name": "Prod", "host": "admin:s3cret@db.example.net", "database": "md:reports?motherduck_token=abc",
                    "sshConfig": [
                        "host": "deploy@bastion-2.example.com", "port": 22,
                        "jumpHosts": [["host": "ops:pw@hop.example.com", "port": 22]]
                    ]
                ]
            ),
            teamName: "Acme"
        )

        let theirs = presentation.rows.map { $0.theirs }
        #expect(theirs[0] == .text("db.example.net"))
        #expect(theirs[1] == .text("md:reports"))
        guard case .code(let ssh)? = theirs[2] else {
            Issue.record("SSH reads as its JSON")
            return
        }
        #expect(ssh.contains(#""host":"bastion-2.example.com""#))
        #expect(ssh.contains(#""host":"hop.example.com""#))
        #expect(!ssh.contains("deploy@") && !ssh.contains("pw"))
        #expect(presentation.rows.allSatisfy { !$0.changedOutOfSight })
    }

    @Test("Two versions that differ only in a hidden part say so, and one that visibly differs does not")
    func changedOutOfSight() {
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c1",
                kind: "library_connection",
                fields: ["host", "name"],
                mine: ["name": "Prod", "host": "app:old-pass@db.example.com"],
                theirs: ["name": "Production", "host": "app:new-pass@db.example.com"]
            ),
            teamName: "Acme"
        )

        let host = presentation.rows.first { $0.field == "host" }
        #expect(host?.mine == .text("db.example.com"))
        #expect(host?.mine == host?.theirs)
        #expect(host?.changedOutOfSight == true)
        #expect(presentation.rows.first { $0.field == "name" }?.changedOutOfSight == false)
    }

    @Test("Driver fields read one per row in the Review sheet's words, never as JSON")
    func driverFieldsInTheFormsWords() {
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "libSQL"))
        traits.fields = [
            ConnectionField(
                id: "libsqlMode",
                label: "Mode",
                fieldType: .dropdown(options: [.init(value: "local", label: "Local File"), .init(value: "remote", label: "Remote")])
            ),
            ConnectionField(id: "databaseUrl", label: "Database URL")
        ]
        let libsql = traits
        let lookup = SyncApprovalLookup(sshProfileName: { _ in nil }, traits: { $0 == "libSQL" ? libsql : nil })
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c1",
                kind: "library_connection",
                fields: ["additionalFields"],
                mine: [
                    "name": "Shop", "type": "libSQL",
                    "additionalFields": ["libsqlMode": "local", "databaseUrl": "libsql://shop.turso.io?authToken=old", "region": "eu"]
                ],
                theirs: [
                    "name": "Shop", "type": "libSQL",
                    "additionalFields": ["libsqlMode": "remote", "databaseUrl": "libsql://shop.turso.io?authToken=new", "region": "eu"]
                ]
            ),
            teamName: "Acme",
            lookup: lookup
        )

        #expect(presentation.rows == [
            Presentation.Row(
                field: "additionalFields/databaseUrl",
                label: "Database URL",
                mine: .text("libsql://shop.turso.io"),
                theirs: .text("libsql://shop.turso.io"),
                changedOutOfSight: true
            ),
            Presentation.Row(field: "additionalFields/libsqlMode", label: "Mode", mine: .text("Local File"), theirs: .text("Remote"))
        ])
    }

    @Test("A file driver's path shows as typed, and a personal record's values stay as this Mac and its devices wrote them")
    func filesAndPersonalRecordsAsTyped() {
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "SQLite"))
        traits.connectionMode = .fileBased
        let sqlite = traits
        let lookup = SyncApprovalLookup(sshProfileName: { _ in nil }, traits: { $0 == "SQLite" ? sqlite : nil })
        let file = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c1",
                kind: "library_connection",
                fields: ["database"],
                mine: ["name": "Reports", "type": "SQLite", "database": "report#old@2024.sqlite"],
                theirs: ["name": "Reports", "type": "SQLite", "database": "report#new@2024.sqlite"]
            ),
            teamName: "Acme",
            lookup: lookup
        )
        let personal = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c2",
                kind: "connection",
                scope: "personal",
                fields: ["host"],
                mine: ["name": "Prod", "host": "admin:mine@db.example.com"],
                theirs: ["name": "Prod", "host": "admin:theirs@db.example.com"]
            ),
            teamName: nil
        )

        #expect(file.rows.map { $0.theirs } == [.text("report#new@2024.sqlite")])
        #expect(file.rows.allSatisfy { !$0.changedOutOfSight })
        #expect(personal.rows.map { $0.theirs } == [.text("admin:theirs@db.example.com")])
    }

    @Test("Each side reads by the driver its own type names, and a URL in a field the catalog does not know is named")
    func perSideDriversAndUnknownURLs() {
        var sqlite = ConnectionTypeTraits(type: DatabaseType(rawValue: "SQLite"))
        sqlite.connectionMode = .fileBased
        let fileDriver = sqlite
        let lookup = SyncApprovalLookup(sshProfileName: { _ in nil }, traits: { $0 == "SQLite" ? fileDriver : nil })
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                "c1",
                kind: "library_connection",
                fields: ["database", "additionalFields"],
                mine: ["name": "Reports", "type": "SQLite", "database": "report#2024.sqlite"],
                theirs: [
                    "name": "Reports", "type": "PostgreSQL", "database": "orders",
                    "additionalFields": ["futureEndpoint": "https://user:secret@db.example/?token=abc"]
                ]
            ),
            teamName: "Acme",
            lookup: lookup
        )

        let database = presentation.rows.first { $0.field == "database" }
        #expect(database?.mine == .text("report#2024.sqlite"))
        #expect(database?.theirs == .text("orders"))
        let endpoint = presentation.rows.first { $0.field == "additionalFields/futureEndpoint" }
        #expect(endpoint?.theirs == .text("https://db.example/"))
        #expect(endpoint?.mine == .notSet)
    }

    @Test("Against a deletion only the side that kept the item has values, and the wording says who deleted it")
    func deletionsShowTheKeptSide() {
        let youDeleted = Presentation(
            conflict: TeamConflictFixture.conflict(fields: ["query"], mine: nil, theirs: ["name": "Orders", "query": "select 2"]),
            teamName: "Acme"
        )
        #expect(youDeleted.shape == .youDeleted)
        #expect(youDeleted.title.contains("Orders"), "The name comes from the team's copy when this Mac deleted its own")
        #expect(youDeleted.rows == [Presentation.Row(field: "query", label: "SQL", mine: nil, theirs: .code("select 2"))])

        let teamDeleted = Presentation(
            conflict: TeamConflictFixture.conflict(fields: ["query"], mine: ["name": "Orders", "query": "select 1"], theirs: nil),
            teamName: "Acme"
        )
        #expect(teamDeleted.shape == .teamDeleted)
        #expect(teamDeleted.rows == [Presentation.Row(field: "query", label: "SQL", mine: .code("select 1"), theirs: nil)])
        #expect(teamDeleted.title != youDeleted.title)
        #expect(teamDeleted.message != youDeleted.message)
    }

    @Test("An item with no name is named by its id, and an unnamed team as your team")
    func fallbacks() {
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict("f1", kind: "library_folder", fields: ["parent_client_id"], mine: ["parent_client_id": "a"], theirs: ["parent_client_id": "b"]),
            teamName: nil
        )

        let labels = presentation.rows.map { $0.label }
        #expect(presentation.title.contains("f1"))
        #expect(presentation.message.contains(String(localized: "your team")))
        #expect(labels == [String(localized: "Folder")])
    }

    @Test("The team's version names who last changed it, a deletion too, and no one when the server names no one")
    func teamVersionNamesItsWriter() {
        let edited = Presentation(conflict: TeamConflictFixture.conflict(), teamName: "Acme", writer: "Grace Hopper")
        #expect(edited.writer == "Grace Hopper")

        let deleted = Presentation(
            conflict: TeamConflictFixture.conflict(fields: ["query"], mine: ["name": "Orders", "query": "select 1"], theirs: nil),
            teamName: "Acme",
            writer: "Grace Hopper"
        )
        #expect(deleted.shape == .teamDeleted)
        #expect(deleted.writer == "Grace Hopper")

        let unnamed = Presentation(conflict: TeamConflictFixture.conflict(), teamName: "Acme", writer: "  ")
        #expect(unnamed.writer == nil)
        #expect(Presentation(conflict: TeamConflictFixture.conflict(), teamName: "Acme").writer == nil)
    }

    @Test("Directional and control characters a teammate wrote show as escapes, and a name stays one short line")
    func hostileTextShowsEveryCharacter() {
        let longName = String(repeating: "Orders\n", count: 200)
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                fields: ["keyword", "query", "x\u{202E}y"],
                mine: ["name": longName, "keyword": "a\u{2066}b", "query": "select 1\n\t-- \u{202E}gnirts\u{202C}", "x\u{202E}y": "1"],
                theirs: ["name": longName, "keyword": "ab", "query": "select 2", "x\u{202E}y": "2"]
            ),
            teamName: "Acme\u{2028}Fake team"
        )

        #expect(!presentation.title.contains("\n"))
        #expect(presentation.title.count < TeamLibraryConflictText.nameLimit + 60)
        #expect(presentation.message.contains("Acme<U+2028>Fake team"))
        let rows = Dictionary(uniqueKeysWithValues: presentation.rows.map { ($0.field, $0) })
        #expect(rows["keyword"]?.mine == .text("a<U+2066>b"))
        #expect(rows["query"]?.mine == .code("select 1\n\t-- <U+202E>gnirts<U+202C>"))
        #expect(rows["x\u{202E}y"]?.label == "x<U+202E>y")
        #expect(TeamLibraryConflictText.visible("Grüße 😀 مرحبا", keepingLineBreaks: false) == "Grüße 😀 مرحبا")
        #expect(TeamLibraryConflictText.visible("👩\u{200D}💻 ❤\u{FE0F}", keepingLineBreaks: false) == "👩\u{200D}💻 ❤\u{FE0F}")
        #expect(TeamLibraryConflictText.visible("a\u{200D}b", keepingLineBreaks: false) == "a<U+200D>b")
    }

    @Test("A joiner shows its code point unless it makes one picture of two", arguments: [
        ("a^\u{200D}", "a^<U+200D>"),
        ("20°\u{200D}C", "20°<U+200D>C"),
        ("©\u{FE0F}", "©<U+FE0F>"),
        ("👩\u{200D}", "👩<U+200D>"),
        ("👩\u{200D}\u{200D}💻", "👩<U+200D><U+200D>💻"),
        ("👩\u{FE0F}", "👩<U+FE0F>"),
        ("❤\u{FE0F}\u{FE0F}", "❤\u{FE0F}<U+FE0F>"),
        ("👩🏽\u{200D}🚒", "👩🏽\u{200D}🚒"),
        ("👩\u{200D}❤\u{FE0F}\u{200D}👩", "👩\u{200D}❤\u{FE0F}\u{200D}👩")
    ])
    func joiners(text: String, shown: String) {
        #expect(TeamLibraryConflictText.visible(text, keepingLineBreaks: false) == shown)
    }

    @Test("A look-alike server shows its xn-- name, and a character nobody sees its code point")
    func lookAlikeServersAndInvisibleCharacters() {
        let presentation = Presentation(
            conflict: TeamConflictFixture.conflict(
                kind: "library_connection",
                fields: ["host", "database"],
                mine: ["name": "Prod", "host": "db.example.com", "database": "sales"],
                theirs: ["name": "Prod", "host": "db.\u{435}xample.com", "database": "sales\u{200B}"]
            ),
            teamName: "Acme"
        )

        let rows = Dictionary(uniqueKeysWithValues: presentation.rows.map { ($0.field, $0) })
        #expect(rows["host"]?.theirs == .text("db.\u{435}xample.com (db.xn--xample-2of.com)"))
        #expect(rows["database"]?.theirs == .text("sales<U+200B>"))
        #expect(rows.values.allSatisfy { !$0.changedOutOfSight })
    }

    @Test("Each side's value, Keep Mine, Keep Theirs and Decide Later are reachable through accessibility")
    func contentThroughAccessibility() async throws {
        var kept: [ConflictChoiceTag] = []
        var later = 0
        let view = TeamLibraryFieldConflictContent(
            presentation: Presentation(conflict: TeamConflictFixture.conflict(), teamName: "Acme"),
            remaining: 2,
            isResolving: false,
            failure: "TablePro couldn't save your choice. Try again.",
            decideLater: { later += 1 },
            keep: { kept.append($0) }
        )
        let window = try await HostedAccessibility.host(view, showing: "team-library-conflict-keep-mine")
        defer { window.orderOut(nil) }

        let mineValue = try #require(HostedAccessibility.element("team-library-conflict-mine-query", in: window))
        let theirsValue = try #require(HostedAccessibility.element("team-library-conflict-theirs-query", in: window))
        #expect(HostedAccessibility.label(of: mineValue) == String(localized: "Your Version") + ", select mine")
        #expect(HostedAccessibility.label(of: theirsValue) == String(localized: "Team's Version") + ", select theirs")
        #expect(HostedAccessibility.element("team-library-conflict-failure", in: window) != nil)

        let mine = try #require(HostedAccessibility.element("team-library-conflict-keep-mine", in: window))
        let theirs = try #require(HostedAccessibility.element("team-library-conflict-keep-theirs", in: window))
        let decideLater = try #require(HostedAccessibility.element("team-library-conflict-later", in: window))
        #expect(HostedAccessibility.label(of: mine) == String(localized: "Keep Mine"))
        #expect(HostedAccessibility.label(of: theirs) == String(localized: "Keep Theirs"))

        HostedAccessibility.press(mine)
        try await waitUntil { kept == [.keepMine] }
        HostedAccessibility.press(theirs)
        try await waitUntil { kept == [.keepMine, .keepTheirs] }
        HostedAccessibility.press(decideLater)
        try await waitUntil { later == 1 }
    }

    @Test("Return keeps neither version, and Escape decides later")
    func returnKeepsNeither() async throws {
        var kept: [ConflictChoiceTag] = []
        var later = 0
        let view = TeamLibraryFieldConflictContent(
            presentation: Presentation(conflict: TeamConflictFixture.conflict(), teamName: "Acme"),
            remaining: 1,
            isResolving: false,
            failure: nil,
            decideLater: { later += 1 },
            keep: { kept.append($0) }
        )
        let window = try await HostedAccessibility.host(view, showing: "team-library-conflict-keep-mine")
        defer { window.orderOut(nil) }

        #expect(!HostedAccessibility.performKeyEquivalent("\r", keyCode: 36, in: window))
        #expect(HostedAccessibility.performKeyEquivalent("\u{1B}", keyCode: 53, in: window))
        try await waitUntil { later == 1 }
        #expect(kept.isEmpty)
    }

    @Test("An item the team deleted shows only this Mac's column")
    func deletionShowsOneColumn() async throws {
        let view = TeamLibraryFieldConflictContent(
            presentation: Presentation(
                conflict: TeamConflictFixture.conflict(fields: ["query"], mine: ["name": "Orders", "query": "select 1"], theirs: nil),
                teamName: "Acme"
            ),
            remaining: 1,
            isResolving: false,
            failure: nil,
            decideLater: {},
            keep: { _ in }
        )
        let window = try await HostedAccessibility.host(view, showing: "team-library-conflict-mine-query")
        defer { window.orderOut(nil) }

        #expect(HostedAccessibility.element("team-library-conflict-theirs-query", in: window) == nil)
        #expect(HostedAccessibility.element("team-library-conflict-failure", in: window) == nil)
    }
}
