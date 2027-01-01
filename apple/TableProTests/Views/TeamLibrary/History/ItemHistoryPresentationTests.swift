//
//  ItemHistoryPresentationTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import Testing

@Suite("Item history words")
@MainActor
struct ItemHistoryPresentationTests {
    private typealias History = ItemHistoryPresentation

    private func rows(
        _ version: TeamLibraryItemInfo,
        current: TeamLibraryItemInfo?,
        isOnThisMac: Bool = true,
        names: [String: String] = [:]
    ) -> [SyncApprovalItem.Row] {
        History.rows(version, current: current, isOnThisMac: isOnThisMac, lookup: .none) { _, id in names[id] }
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

        #expect(History.isCurrent(ItemHistoryFixture.version(2, item), current: item))
        #expect(!History.isCurrent(ItemHistoryFixture.version(1, ItemHistoryFixture.queryItem("select 2")), current: item))
        #expect(!History.isCurrent(ItemHistoryFixture.version(1, item), current: nil))
    }

    @Test("The question names a password to type again, an edit that gives way and a review it answers")
    func notes() {
        let item = ItemHistoryFixture.connectionItem([:])
        let version = ItemHistoryFixture.version(1, item, asksPassword: true)
        let waiting = RecordApprovalInfo(
            record: SyncRecordRef(scope: "v1", kind: "library_connection", recordId: "C1"),
            name: nil, newRecord: false, digest: "d", fields: []
        )

        let all = History.notes(version, unsentEdit: true, vaultID: "v1", waiting: [waiting])
        let none = History.notes(ItemHistoryFixture.version(1, item), unsentEdit: false, vaultID: "v2", waiting: [waiting])

        #expect(all.count == 3)
        #expect(all.last?.contains("answers the review") == true)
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
        ("sync.changed", .loadAgain, "changed just now"),
        ("sync.team_library.item_gone", .loadAgain, "isn't there anymore"),
        ("sync.team_library.needs_approval", .review, "needs your approval"),
        ("sync.team_library.in_conflict", .conflict, "two places"),
        ("sync.team_library.not_pulled", .none, "hasn't read the vault"),
        ("sync.team_library.id_case_collision", .none, "two items under this id"),
        ("sync.interactive_sign_in_required", .signIn, "license key"),
        ("sync.device_not_approved", .approveDevice, "Approve this Mac"),
    ])
    func refusals(code: String, step: ItemHistoryStep, words: String) {
        let problem = History.problem(FakeTeamConflictEngine.failure(code))

        #expect(problem?.step == step)
        #expect(problem?.text.contains(words) == true)
    }

    @Test("A person or device whose name hides a character shows it, and a deleted account has words")
    func writers() {
        let hidden = VaultPersonInfo(account: "acct_b", name: "B\u{202E}inh", email: nil, isSelf: false)

        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, writtenBy: nil)) == "Someone whose account was deleted")
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, writtenBy: hidden)).contains("<U+202E>"))
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, thisDevice: true)) == "An, on this Mac")
        #expect(History.detail(of: ItemHistoryFixture.version(1, nil, deviceName: "Studio")) == "An, on Studio")
    }

    @Test("Clearing says a password in a query has to be changed, for a query and for a whole vault")
    func clearing() {
        let query = History.clearConsequence(of: .query, isDeleted: false, vault: "Acme")
        let connection = History.clearConsequence(of: .connection, isDeleted: true, vault: "Acme")

        #expect(query.contains("change that password too"))
        #expect(!connection.contains("password"))
        #expect(connection.contains("can't come back"))
        #expect(History.clearVaultConsequence().contains("change that password too"))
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
