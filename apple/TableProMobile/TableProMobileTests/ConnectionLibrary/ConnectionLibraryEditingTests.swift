import Foundation
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import TableProSSHTransport
import Testing

@Suite("Connection library editing")
struct ConnectionLibraryEditingTests {
    @Test("A new connection goes to the end of its group, and a missing group counts as ungrouped")
    func addingPlacesAtEnd() {
        let groupId = UUID()
        let grouped = DatabaseConnection(name: "A", type: .mysql, groupId: groupId, sortOrder: 4)
        let loose = DatabaseConnection(name: "B", type: .mysql, sortOrder: 7)
        let orphan = DatabaseConnection(name: "Orphan", type: .mysql, groupId: UUID(), sortOrder: 9)
        let existing = [grouped, loose, orphan]

        let intoGroup = ConnectionLibraryEditing.adding(
            DatabaseConnection(name: "New", type: .mysql, groupId: groupId),
            to: existing,
            groups: [ConnectionGroup(id: groupId, name: "Group")]
        )
        let ungrouped = ConnectionLibraryEditing.adding(
            DatabaseConnection(name: "Loose", type: .mysql),
            to: existing,
            groups: [ConnectionGroup(id: groupId, name: "Group")]
        )

        #expect(intoGroup.connections.last?.sortOrder == 5)
        #expect(ungrouped.connections.last?.sortOrder == 10)
    }

    @Test("Editing a connection into another group puts it at the end there, and an edit in place keeps its spot")
    func updatingMovesOnlyOnGroupChange() throws {
        let groupId = UUID()
        let member = DatabaseConnection(name: "Member", type: .mysql, groupId: groupId, sortOrder: 3)
        let editing = DatabaseConnection(name: "Editing", type: .mysql, sortOrder: 1)

        let inPlace = try #require(ConnectionLibraryEditing.mutatingConnection(
            editing.id, in: [member, editing], groups: [ConnectionGroup(id: groupId, name: "Group")]
        ) { $0.name = "Renamed" })

        let moved = try #require(ConnectionLibraryEditing.mutatingConnection(
            editing.id, in: [member, editing], groups: [ConnectionGroup(id: groupId, name: "Group")]
        ) { $0.groupId = groupId })

        #expect(inPlace.connections.first { $0.id == editing.id }?.sortOrder == 1)
        #expect(inPlace.changedConnectionIds == [editing.id])
        #expect(moved.connections.first { $0.id == editing.id }?.sortOrder == 4)
    }

    @Test("Editing a connection that is no longer stored changes nothing")
    func mutatingMissingConnection() {
        let stored = DatabaseConnection(name: "Stored", type: .mysql)

        let change = ConnectionLibraryEditing.mutatingConnection(UUID(), in: [stored], groups: []) {
            $0.name = "Resurrected"
        }

        #expect(change == nil)
    }

    @Test("An edit that leaves the record as it was reports no changed connection")
    func mutatingWithoutChange() throws {
        let stored = DatabaseConnection(name: "Stored", type: .mysql, sortOrder: 3)

        let change = try #require(ConnectionLibraryEditing.mutatingConnection(
            stored.id, in: [stored], groups: []
        ) { $0.name = "Stored" })

        #expect(change.changedConnectionIds.isEmpty)
        #expect(change.connections == [stored])
    }

    @Test("A file picked in its other spelling of é, or access given in it, is a change")
    func otherSpellingIsAChange() throws {
        let stored = DatabaseConnection(
            name: "Cube", type: .duckdb, database: "/data/caf\u{E9}.duckdb",
            additionalFields: ["duckdbFileAccessPath": "/data/caf\u{E9}.duckdb"]
        )

        let respelled = try #require(ConnectionLibraryEditing.mutatingConnection(stored.id, in: [stored], groups: []) {
            $0.database = "/data/cafe\u{301}.duckdb"
        })
        let regranted = try #require(ConnectionLibraryEditing.mutatingConnection(stored.id, in: [stored], groups: []) {
            $0.additionalFields["duckdbFileAccessPath"] = "/data/cafe\u{301}.duckdb"
        })

        #expect(respelled.changedConnectionIds == [stored.id])
        #expect(Array(try #require(respelled.connections.first).database.utf8) == Array("/data/cafe\u{301}.duckdb".utf8))
        #expect(regranted.changedConnectionIds == [stored.id])
    }

    @Test("A group edit keeps its place unless its parent changes")
    func groupEditKeepsSortOrder() throws {
        let parent = ConnectionGroup(name: "Parent", sortOrder: 0)
        let sibling = ConnectionGroup(name: "Sibling", sortOrder: 0, parentId: parent.id)
        let editing = ConnectionGroup(name: "Editing", sortOrder: 5)
        let groups = [parent, sibling, editing]

        let renamed = try #require(ConnectionLibraryEditing.mutatingGroup(editing.id, in: groups) {
            $0.name = "Renamed"
        })
        let moved = try #require(ConnectionLibraryEditing.mutatingGroup(editing.id, in: groups) {
            $0.parentId = parent.id
        })

        #expect(renamed.changed)
        #expect(renamed.groups.first { $0.id == editing.id }?.sortOrder == 5)
        #expect(moved.groups.first { $0.id == editing.id }?.sortOrder == 1)
        #expect(ConnectionLibraryEditing.mutatingGroup(UUID(), in: groups) { $0.name = "Gone" } == nil)
    }

    @Test("A tag edit touches that one tag")
    func mutatingTagTouchesOneTag() throws {
        let edited = ConnectionTag(name: "staging", color: .blue)
        let other = ConnectionTag(name: "prod", color: .red)

        let result = try #require(ConnectionLibraryEditing.mutatingTag(edited.id, in: [edited, other]) {
            $0.name = "stage"
        })
        let untouched = try #require(ConnectionLibraryEditing.mutatingTag(edited.id, in: [edited, other]) {
            $0.color = .blue
        })

        #expect(result.changed)
        #expect(result.tags.map(\.name) == ["stage", "prod"])
        #expect(result.tags.last == other)
        #expect(!untouched.changed)
        #expect(ConnectionLibraryEditing.mutatingTag(UUID(), in: [edited]) { $0.name = "Gone" } == nil)
    }

    @Test("Moving before a sibling renumbers that group in the new order")
    func movingBeforeRenumbers() {
        let a = DatabaseConnection(name: "A", type: .mysql, sortOrder: 0)
        let b = DatabaseConnection(name: "B", type: .mysql, sortOrder: 1)
        let c = DatabaseConnection(name: "C", type: .mysql, sortOrder: 2)

        let change = ConnectionLibraryEditing.moving([c.id], toGroup: nil, before: a.id, in: [a, b, c], groups: [])

        let order = LibrarySorting.sorted(change.connections, mode: .manual).map(\.id)
        #expect(order == [c.id, a.id, b.id])
    }

    @Test("A duplicate sits right after its source, keeps its settings and is not a favorite")
    func duplicateFollowsSource() {
        let tagId = UUID()
        let a = DatabaseConnection(
            name: "A", type: .postgresql, color: .red, queryTimeoutSeconds: 30,
            tagIds: [tagId], sortOrder: 0, isFavorite: true
        )
        let b = DatabaseConnection(name: "B", type: .mysql, sortOrder: 1)

        let result = ConnectionLibraryEditing.duplicating(a, named: "A Copy", in: [a, b], validGroupIds: [])

        let order = LibrarySorting.sorted(result.change.connections, mode: .manual).map(\.id)
        #expect(order == [a.id, result.copy.id, b.id])
        #expect(result.copy.name == "A Copy")
        #expect(result.copy.color == .red)
        #expect(result.copy.queryTimeoutSeconds == 30)
        #expect(result.copy.tagIds == [tagId])
        #expect(!result.copy.isFavorite)
        #expect(result.change.changedConnectionIds.contains(b.id))
    }

    @Test("A duplicate starts without the Mac's SSH route, which its record never carries")
    func duplicateDropsTheMacRoute() throws {
        var source = DatabaseConnection(
            name: "Alias",
            type: .postgresql,
            sshEnabled: true,
            sshConfiguration: SSHConfiguration(host: "db", username: "")
        )
        source.sshRoute = PublishedSSHRoute(
            publisher: UUID(),
            input: try #require(source.sshConfiguration).publishedRouteInput,
            hops: [],
            target: .init(alias: "db", host: "10.0.0.5", port: 22, username: "deploy")
        )

        let result = ConnectionLibraryEditing.duplicating(source, named: "Alias Copy", in: [source], validGroupIds: [])

        #expect(result.copy.sshRoute == nil)
        #expect(result.copy.sshConfiguration == source.sshConfiguration)
    }

    @Test("Deleting a group deletes its subgroups and moves all their connections to Ungrouped")
    func deletingGroupCascades() {
        let top = ConnectionGroup(name: "Clients", sortOrder: 0)
        let middle = ConnectionGroup(name: "Acme", sortOrder: 0, parentId: top.id)
        let bottom = ConnectionGroup(name: "Europe", sortOrder: 0, parentId: middle.id)
        let unrelated = ConnectionGroup(name: "Internal", sortOrder: 1)
        let loose = DatabaseConnection(name: "Loose", type: .mysql, sortOrder: 2)
        let deep = DatabaseConnection(name: "Deep", type: .mysql, groupId: bottom.id, sortOrder: 0)
        let kept = DatabaseConnection(name: "Kept", type: .mysql, groupId: unrelated.id, sortOrder: 0)

        let change = ConnectionLibraryEditing.deletingGroup(
            top.id,
            groups: [top, middle, bottom, unrelated],
            connections: [loose, deep, kept]
        )

        #expect(Set(change.removedGroupIds) == [top.id, middle.id, bottom.id])
        #expect(change.groups.map(\.id) == [unrelated.id])
        let movedDeep = change.connections.first { $0.id == deep.id }
        #expect(movedDeep?.groupId == nil)
        #expect(movedDeep?.sortOrder == 3)
        #expect(change.connections.first { $0.id == kept.id }?.groupId == unrelated.id)
        #expect(change.changedConnectionIds == [deep.id])
    }

    @Test("Favoriting reports only the connections whose flag changed")
    func favoritingReportsChanges() {
        let already = DatabaseConnection(name: "Already", type: .mysql, isFavorite: true)
        let plain = DatabaseConnection(name: "Plain", type: .mysql)

        let change = ConnectionLibraryEditing.settingFavorite([already.id, plain.id], to: true, in: [already, plain])

        #expect(change.changedConnectionIds == [plain.id])
        #expect(change.connections.allSatisfy { $0.isFavorite })
    }

    @Test("A rename is trimmed and a blank one changes nothing")
    func renaming() {
        let prod = DatabaseConnection(name: "Prod", type: .mysql)

        let renamed = ConnectionLibraryEditing.renaming(prod.id, to: "  Production ", in: [prod])
        let blank = ConnectionLibraryEditing.renaming(prod.id, to: "   ", in: [prod])

        #expect(renamed.connections.first?.name == "Production")
        #expect(blank.changedConnectionIds.isEmpty)
    }

    @Test("Tag counts include every tag on a connection, not only the first")
    func tagCountsReadEveryTag() {
        let first = UUID()
        let second = UUID()
        let both = DatabaseConnection(name: "Both", type: .mysql, tagIds: [first, second])
        let onlySecond = DatabaseConnection(name: "Second", type: .mysql, tagIds: [second])

        let counts = ConnectionLibraryEditing.tagUsageCounts(in: [both, onlySecond])

        #expect(counts[first] == 1)
        #expect(counts[second] == 2)
    }

    @Test("A group cannot go past three levels or under its own subgroup")
    func groupPlacementIsChecked() throws {
        let one = ConnectionGroup(name: "1")
        let two = ConnectionGroup(name: "2", parentId: one.id)
        let three = ConnectionGroup(name: "3", parentId: two.id)
        let groups = [one, two, three]

        #expect(ConnectionLibraryEditing.addingGroup(ConnectionGroup(name: "4", parentId: three.id), to: groups) == nil)
        let added = try #require(ConnectionLibraryEditing.addingGroup(ConnectionGroup(name: "Sibling", parentId: one.id), to: groups))
        #expect(added.last?.sortOrder == 1)

        #expect(ConnectionLibraryEditing.mutatingGroup(one.id, in: groups) { $0.parentId = two.id } == nil)
    }

    @Test("Deleting a tag drops it and strips it from exactly the connections that carry it")
    func deletingTagStripsCarriers() throws {
        let doomed = ConnectionTag(name: "Staging")
        let other = ConnectionTag(name: "Billing")
        let carrier = DatabaseConnection(name: "Carrier", type: .mysql, tagIds: [doomed.id])
        let sharer = DatabaseConnection(name: "Sharer", type: .mysql, tagIds: [other.id, doomed.id])
        let bystander = DatabaseConnection(name: "Bystander", type: .mysql, tagIds: [other.id])

        let change = try #require(ConnectionLibraryEditing.deletingTag(
            doomed.id,
            tags: [doomed, other],
            connections: [carrier, sharer, bystander]
        ))

        #expect(change.tags == [other])
        #expect(change.removedTagId == doomed.id)
        #expect(change.connections.map(\.tagIds) == [[], [other.id], [other.id]])
        #expect(change.connections[2] == bystander)
        #expect(change.changedConnectionIds == [carrier.id, sharer.id])
    }

    @Test("A built-in or unknown tag cannot be deleted or offered for deletion")
    func presetAndUnknownTagsAreRefused() throws {
        let preset = try #require(ConnectionTag.presets.first)
        let tags = ConnectionTag.presets
        let carrier = DatabaseConnection(name: "Carrier", type: .mysql, tagIds: [preset.id])

        #expect(ConnectionLibraryEditing.deletingTag(preset.id, tags: tags, connections: [carrier]) == nil)
        #expect(ConnectionLibraryEditing.tagDeletionRequest(preset.id, tags: tags, connections: [carrier]) == nil)
        #expect(ConnectionLibraryEditing.deletingTag(UUID(), tags: tags, connections: [carrier]) == nil)
        #expect(ConnectionLibraryEditing.tagDeletionRequest(UUID(), tags: tags, connections: [carrier]) == nil)
    }

    @Test("The prompt counts exactly the connections the delete rewrites, a repeated tag once")
    func promptCountMatchesTheChange() throws {
        let doomed = ConnectionTag(name: "Staging")
        let connections = [
            DatabaseConnection(name: "Twice", type: .mysql, tagIds: [doomed.id, doomed.id]),
            DatabaseConnection(name: "Once", type: .mysql, tagIds: [doomed.id]),
            DatabaseConnection(name: "None", type: .mysql)
        ]

        let change = try #require(ConnectionLibraryEditing.deletingTag(doomed.id, tags: [doomed], connections: connections))
        let request = try #require(ConnectionLibraryEditing.tagDeletionRequest(doomed.id, tags: [doomed], connections: connections))

        #expect(request.tag == doomed)
        #expect(request.connectionCount == 2)
        #expect(request.connectionCount == change.changedConnectionIds.count)
    }

    @Test("The prompt names the tag and how many connections lose it")
    func promptMessages() {
        let tag = ConnectionTag(name: "Staging")

        #expect(TagDeletionRequest(tag: tag, connectionCount: 0).message == "“Staging” is not on any connection.")
        #expect(TagDeletionRequest(tag: tag, connectionCount: 1).message == "“Staging” will be removed from 1 connection.")
        #expect(TagDeletionRequest(tag: tag, connectionCount: 3).message == "“Staging” will be removed from 3 connections.")
    }
}
