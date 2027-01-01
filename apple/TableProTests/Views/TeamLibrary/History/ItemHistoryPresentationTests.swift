//
//  ItemHistoryPresentationTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

@Suite("Item history words")
@MainActor
struct ItemHistoryPresentationTests {
    private typealias History = ItemHistoryPresentation

    private func rows(
        _ version: TeamLibraryItemInfo,
        current: TeamLibraryItemInfo?,
        isOnThisMac: Bool = true,
        everyField: Bool = false,
        names: [String: String] = [:]
    ) -> [SyncApprovalItem.Row] {
        History.rows(version, current: current, isOnThisMac: isOnThisMac, lookup: .none, everyField: everyField) { _, id in
            names[id]
        }
    }

    private func read(
        _ current: TeamLibraryItemInfo?,
        versions: [ItemVersionInfo] = [],
        unsentEdit: Bool = false,
        local: TeamLibraryItemInfo? = nil,
        mayBeOld: Bool = false
    ) -> ItemHistoryRead {
        ItemHistoryRead(
            info: ItemHistoryInfo(current: current, unsentEdit: unsentEdit, versions: versions), local: local, mayBeOld: mayBeOld
        )
    }

    @Test("A version shows only what it has other than the vault's copy, with both values")
    func onlyDifferences() {
        let now = ItemHistoryFixture.connectionItem([:])
        let old = ItemHistoryFixture.connectionItem(["host": "old.internal", "port": 5_433])

        let shown = rows(old, current: now)

        #expect(shown.map(\.id) == ["/host", "/port"])
        #expect(shown.first?.from == .text("db.internal"))
        #expect(shown.first?.to == .text("old.internal"))
    }

    @Test("A connection's tunnel, jump hosts and startup commands are in the question")
    func wholeAddress() {
        let now = ItemHistoryFixture.connectionItem(["sshConfig": ["enabled": true, "host": "bastion"]])
        let old = ItemHistoryFixture.connectionItem([
            "sshConfig": ["enabled": true, "host": "old-bastion", "jumpHosts": [["host": "hop"]]],
            "startupCommands": "SET ROLE admin", "sshProfileId": "p1",
        ])

        let ids = Set(rows(old, current: now).map(\.id))

        #expect(ids == ["/sshConfig/host", "/sshConfig/jumpHosts", "/startupCommands", "/sshProfileId"])
    }

    @Test("The question about a connection names every setting the version has, changed or not")
    func everySetting() {
        let shared: [String: Any] = [
            "safeModeLevel": "silent", "aiPolicy": "alwaysAllow", "newerMember": "x", "color": "red", "connectTimeoutSeconds": 30,
            "sslConfig": ["mode": "Required"], "additionalFields": ["newerField": "y"],
        ]
        let now = ItemHistoryFixture.connectionItem(shared.merging(["username": "ops"]) { $1 })

        let shown = rows(ItemHistoryFixture.connectionItem(shared), current: now, everyField: true)

        #expect(Set(shown.map(\.id)) == [
            "/type", "/host", "/port", "/username", "/safeModeLevel", "/aiPolicy", "/newerMember", "/sslConfig/mode",
            "/additionalFields/newerField", "/sshConfig/enabled",
        ])
        #expect(!rows(ItemHistoryFixture.connectionItem([:]), current: now).contains { $0.id == "/newerMember" })
        #expect(rows(ItemHistoryFixture.connectionItem([:]), current: now, everyField: true).contains {
            $0.id == "/newerMember" && $0.from == nil
                && $0.to == .text(String(format: String(localized: "%@ (not used from a team)"), "x"))
        })
        #expect(shown.first { $0.id == "/host" }?.to == .text("db.internal"))
        #expect(shown.filter { $0.from != nil }.map(\.id) == ["/username"])
    }

    @Test("The question says when a connection uses no tunnel, and what a missing host connects to")
    func statedSettings() {
        let bare = ItemHistoryFixture.connectionItem(["host": ""])
        let tunnel = ItemHistoryFixture.connectionItem(["sshConfig": ["enabled": true, "host": "bastion"]])

        let direct = rows(bare, current: ItemHistoryFixture.connectionItem(["host": "", "username": "ops"]), everyField: true)
        let dropped = rows(ItemHistoryFixture.connectionItem([:]), current: tunnel, everyField: true)

        #expect(direct.first { $0.id == "/sshConfig/enabled" }?.to == .text("Off"))
        #expect(direct.first { $0.id == "/host" }?.to == .text("localhost, since no host is set"))
        #expect(dropped.first { $0.id == "/sshConfig/enabled" }?.from == .text("On"))
        #expect(dropped.first { $0.id == "/sshConfig/enabled" }?.to == .text("Off"))
        #expect(direct.first { $0.id == "/safeModeLevel" }?.to == .text(SafeModeLevel.silent.displayName))
    }

    @Test("A missing host is no row beside a list the driver connects to instead", arguments: [
        ("MongoDB", "mongoHosts", false), ("Elasticsearch", "esHosts", false), ("Kafka", "kafkaBootstrapServers", true),
    ])
    func hostLists(type: String, field: String, showsHost: Bool) {
        func item(_ list: String) -> TeamLibraryItemInfo {
            ItemHistoryFixture.connectionItem(["type": type, "host": "", "additionalFields": [field: list]])
        }

        let listed = rows(item("a.internal:1,b.internal:2"), current: item("a.internal:1"), everyField: true)
        let blank = rows(item(" , "), current: item("a.internal:1"), everyField: true)

        #expect(listed.contains { $0.id == "/host" } == showsHost)
        #expect(blank.contains { $0.id == "/host" })
    }

    @Test("The question says what SSL/TLS the vault's copy had, whether or not either copy names a mode", arguments: [
        (["serverName": "db"], nil, "Verify Identity", "Disabled"),
        (nil, ["serverName": "db"], "Disabled", "Verify Identity"),
        (["mode": "Required"], ["serverName": "db"], "Required", "Verify Identity"),
        (["serverName": "db"], ["mode": "Verify Identity"], nil, "Verify Identity"),
        (nil, nil, nil, "Disabled"),
    ] as [([String: String]?, [String: String]?, String?, String)])
    func modeFromBefore(vault: [String: String]?, version: [String: String]?, from: String?, to: String) {
        func item(_ ssl: [String: String]?) -> TeamLibraryItemInfo {
            ItemHistoryFixture.connectionItem(ssl.map { ["sslConfig": $0] } ?? [:])
        }
        func shown(_ mode: String) -> SyncApprovalItem.Value? {
            TableProPluginKit.SSLMode(rawValue: mode).map { .text($0.displayLabel) }
        }

        let row = rows(item(version), current: item(vault), everyField: true).first { $0.id == "/sslConfig/mode" }

        #expect(row?.to == shown(to))
        #expect(row?.from == from.flatMap(shown))
    }

    @Test("The question says which tunnel the vault's copy had when the version has none")
    func tunnelFromBefore() {
        let bare = ItemHistoryFixture.connectionItem([:])
        let ssh = ItemHistoryFixture.connectionItem(["sshConfig": ["enabled": true, "host": "bastion"]])
        let kubectl = ItemHistoryFixture.connectionItem([
            "tunnelCommand": ["method": "kubectl", "kubernetesResource": "svc/db"],
        ])

        let fromSSH = rows(bare, current: ssh, everyField: true).first { $0.id == "/sshConfig/enabled" }
        let fromKubectl = rows(bare, current: kubectl, everyField: true)
        let toSSH = rows(ssh, current: bare, everyField: true).first { $0.id == "/sshConfig/enabled" }

        #expect(fromSSH?.from == .text("On"))
        #expect(fromSSH?.to == .text("Off"))
        let method = fromKubectl.first { $0.id == "/tunnelCommand/method" }
        #expect(method?.from != nil)
        #expect(method?.from != .notSet)
        #expect(method?.to == .notSet)
        #expect(fromKubectl.contains { $0.id == "/sshConfig/enabled" && $0.from == nil && $0.to == .text("Off") })
        #expect(toSSH?.from == .text("Off"))
        #expect(toSSH?.to == .text("On"))
    }

    @Test("An SSL mode the driver overrides to the one from before shows once")
    func overriddenMode() {
        func item(_ mode: String) -> TeamLibraryItemInfo {
            ItemHistoryFixture.connectionItem(["type": "Kafka", "sslConfig": ["mode": mode]])
        }

        let row = rows(item("Required"), current: item("Disabled"), everyField: true).first { $0.id == "/sslConfig/mode" }

        #expect(row?.from == nil)
        #expect(row?.to == .text(TableProPluginKit.SSLMode.disabled.displayLabel))
    }

    @Test("A member's name this Mac has no words for shows its hidden characters, and a long one is cut")
    func unknownNames() {
        let now = ItemHistoryFixture.queryItem("select 1")
        let hidden = TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": "select 1", "sort_order": 0, "a\u{202E}\nb": 1])
        let long = ItemHistoryFixture.connectionItem([String(repeating: "x", count: 200): 1])

        #expect(rows(hidden, current: now).map(\.label) == ["a<U+202E><U+000A>b"])
        #expect(rows(long, current: ItemHistoryFixture.connectionItem([:])).first?.label == String(repeating: "x", count: 80) + "…")
        let stem = String(repeating: "x", count: 100)
        let two = ItemHistoryFixture.connectionItem([stem + "a": 1, stem + "b": 2])
        #expect(Set(rows(two, current: ItemHistoryFixture.connectionItem([:])).map(\.label)).count == 2)
        #expect(History.name(of: ItemHistoryFixture.queryItem("", name: "A\nThe vault has it like this now.")) == "A<U+000A>The vault has it like this now.")
    }

    @Test("The whole address shows for a deleted connection and for one this Mac never took")
    func wholeWithoutCopy() {
        let item = ItemHistoryFixture.connectionItem([:])

        for shown in [rows(item, current: nil), rows(item, current: item, isOnThisMac: false)] {
            #expect(Set(shown.map(\.id)).isSuperset(of: ["/type", "/host", "/port", "/username"]))
            #expect(shown.allSatisfy { $0.from == nil })
        }
    }

    @Test("A query shows its text with its line breaks, and its folder by name")
    func queryRows() {
        let shown = rows(
            ItemHistoryFixture.queryItem("select 1\nfrom a", folder: "f1"),
            current: ItemHistoryFixture.queryItem("select 1\nfrom b"),
            names: ["f1": "Reports"]
        )

        #expect(shown.map(\.label) == ["SQL", "Folder"])
        #expect(shown.first?.from == .code("select 1\nfrom b"))
        #expect(shown.first?.to == .code("select 1\nfrom a"))
        #expect(shown.last?.to == .text("Reports"))
    }

    @Test("A query whose folder is gone comes back at the top level, and a whole one leaves its position out")
    func folderGone() {
        let shown = rows(ItemHistoryFixture.queryItem("select 1", folder: "gone"), current: nil)

        #expect(shown.first { $0.id == "/folder_client_id" }?.to == .notSet)
        #expect(!shown.contains { $0.id == "/sort_order" })
    }

    @Test("A version the vault already has is the current one, and a deleted item has none")
    func current() {
        let item = ItemHistoryFixture.queryItem("select 1")

        #expect(History.isCurrent(ItemHistoryFixture.version(2, item), in: read(item)))
        #expect(!History.isCurrent(ItemHistoryFixture.version(1, ItemHistoryFixture.queryItem("select 2")), in: read(item)))
        #expect(!History.isCurrent(ItemHistoryFixture.version(1, item), in: read(nil)))
        #expect(!History.isCurrent(ItemHistoryFixture.version(2, item), in: read(item, mayBeOld: true)))
    }

    @Test("The question is asked again once the vault's copy, an edit here, the password or the version itself is another")
    func moves() {
        let (item, other) = (ItemHistoryFixture.queryItem("select 1"), ItemHistoryFixture.queryItem("select 2"))
        let version = ItemHistoryFixture.version(1, other)
        let shown = read(item, versions: [version])
        func moved(_ now: ItemHistoryRead) -> Bool { History.moved(from: shown, to: now, digest: "d1") }

        #expect(!moved(shown))
        #expect(!moved(read(item, versions: [ItemHistoryFixture.version(2, item), version], mayBeOld: true)))
        #expect(moved(read(other, versions: [version])))
        #expect(moved(read(nil, versions: [version])))
        #expect(moved(read(item, versions: [version], unsentEdit: true)))
        #expect(moved(read(item, versions: [ItemHistoryFixture.version(1, other, asksPassword: true)])))
        #expect(moved(read(item)))
    }

    @Test("A value this Mac kept is answered too, but not one that no Mac takes or an edit of its own")
    func keptValues() {
        let current = ItemHistoryFixture.connectionItem(["host": "new.internal", "startupCommands": "SET ROLE admin", "localOnly": true])
        let version = ItemHistoryFixture.version(1, ItemHistoryFixture.connectionItem([:]))
        func notes(_ local: TeamLibraryItemInfo, unsentEdit: Bool = false) -> [String] {
            History.notes(version, in: read(current, unsentEdit: unsentEdit, local: local), vaultID: "v1", waiting: [])
        }

        let refused = notes(ItemHistoryFixture.connectionItem([:]))

        #expect(refused.count == 1)
        #expect(refused.first?.contains("kept its own values") == true)
        #expect(notes(ItemHistoryFixture.connectionItem(["host": "new.internal"])).isEmpty)
        #expect(notes(ItemHistoryFixture.connectionItem([:]), unsentEdit: true).map { $0.contains("is dropped") } == [true])
    }

    @Test("The question names a password to type again, an edit that gives way and a review it answers")
    func notes() {
        let item = ItemHistoryFixture.connectionItem([:])
        let version = ItemHistoryFixture.version(1, item, asksPassword: true)
        let waiting = RecordApprovalInfo(
            record: SyncRecordRef(scope: "v1", kind: "library_connection", recordId: "C1"),
            name: nil, newRecord: false, digest: "d", fields: []
        )

        let all = History.notes(version, in: read(item, unsentEdit: true, mayBeOld: true), vaultID: "v1", waiting: [waiting])
        let none = History.notes(ItemHistoryFixture.version(1, item), in: read(item), vaultID: "v2", waiting: [waiting])

        #expect(all.count == 4)
        #expect(all.first?.contains("out of date") == true)
        #expect(all.last?.contains("only the ones it changes") == true)
        #expect(none.isEmpty)
    }

    @Test("Each answer to a restore has its own words, and a conflict goes on to its question")
    func outcomes() {
        #expect(History.outcome(of: .unchanged) == "The vault already has it like this.")
        #expect(History.outcome(of: .published(1)) == "The version is restored.")
        #expect(History.outcome(of: .queued(.offline))?.contains("once this Mac is online") == true)
        #expect(History.outcome(of: .queued(.rotationDue))?.contains("key change") == true)
        #expect(History.outcome(of: .conflicts(1)) == nil)
    }

    @Test("Each refusal says what it is and leads to its next step", arguments: [
        ("sync.network", ItemHistoryStep.none, "needs a connection"),
        ("sync.not_found", .accessAgain, "no version history"),
        ("sync.vault_role_required", .accessAgain, "role in this vault"),
        ("sync.team_library.not_writable", .accessAgain, "role in this vault"),
        ("sync.changed", .loadAgain, "Look again"),
        ("sync.team_library.item_gone", .loadAgain, "isn't there anymore"),
        ("sync.team_library.needs_approval", .review, "needs your approval"),
        ("sync.team_library.in_conflict", .conflict, "two places"),
        ("sync.team_library.not_pulled", .none, "hasn't read the vault"),
        ("sync.team_library.id_case_collision", .none, "two items under this id"),
        ("sync.interactive_sign_in_required", .signIn, "license key"),
        ("sync.device_not_approved", .approveDevice, "Approve this Mac"),
    ])
    func refusals(code: String, step: ItemHistoryStep, words: String) {
        let problem = History.problem(TeamConflictFixture.failure(code))

        #expect(problem?.step == step)
        #expect(problem?.text.contains(words) == true)
    }

    @Test("A person or device whose name hides a character shows it, and a deleted account has words")
    func writers() {
        let hidden = VaultPersonInfo(account: "acct_b", name: "B\u{202E}inh", email: nil, isSelf: false)

        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, writtenBy: nil)) == "Someone whose account was deleted")
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, writtenBy: hidden)).contains("<U+202E>"))
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil)) == "By An")
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, thisDevice: true)) == "On this Mac, by An")
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, deviceName: "Studio")) == "On “Studio”, by An")
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, deviceName: "this Mac")) == "On “this Mac”, by An")
    }

    @Test("Clearing says it is for good, what stays behind, and that a typed password has to be changed")
    func clearing() {
        let query = History.clearConsequence(of: .query, isDeleted: false, vault: "Acme")
        let connection = History.clearConsequence(of: .connection, isDeleted: true, vault: "Acme")

        let folder = History.clearConsequence(of: .folder, isDeleted: false, vault: "Acme")
        let vault = History.clearVaultConsequence(vault: "Acme")

        #expect([query, connection, folder, vault].allSatisfy { $0.contains("This can't be undone.") })
        #expect(query.contains("in the query, change that password too"))
        #expect(connection.contains("its URL or a command, change that password too"))
        #expect(!folder.contains("password"))
        #expect([connection, vault].allSatisfy { $0.contains("can't come back") && $0.contains("still keep its last version") })
        #expect(vault.contains("change that password too"))
    }

    @Test("Deleted items are listed by name, and those without one come last")
    func deletedRows() {
        let shown = DeletedVaultItemsModel.rows([
            DeletedVaultItemInfo(item: TeamLibraryItemRef(kind: .folder, id: "f1"), last: nil),
            DeletedVaultItemInfo(item: ItemHistoryFixture.query, last: ItemHistoryFixture.queryItem("select 1", name: "Zebra")),
            DeletedVaultItemInfo(
                item: TeamLibraryItemRef(kind: .connection, id: "c1"), last: ItemHistoryFixture.connectionItem([:])
            ),
        ])

        #expect(shown.map(\.name) == ["Prod", "Zebra", nil])
    }
}
